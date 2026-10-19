import { useState } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { useDocumentAuthoring, type GeneratedDocument } from './DocumentAuthoring';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const paths = ['C:\\disposable\\cv.md'];
const savedCv: GeneratedDocument = { id: '42', kind: 'cv', content: '# Original CV', generatedContent: '# Original CV', updatedAt: 'now' };
const savedLetter: GeneratedDocument = { id: '43', kind: 'cover_letter', content: '# Original letter', generatedContent: '# Original letter', updatedAt: 'now' };

// The same interface as App: the caller supplies selection/readiness and owns
// the Evaluation aggregate; all authoring actions are exercised through the UI.
function AuthoringDesk({ saved = false, posting = 'Rust engineer', visible = true, documents: initialDocuments = [] }: {
  saved?: boolean; posting?: string; visible?: boolean; documents?: GeneratedDocument[];
}) {
  const [documents, setDocuments] = useState(initialDocuments);
  const authoring = useDocumentAuthoring({
    evaluation: saved ? { id: '40', posting: 'Rust engineer', documents } : null,
    posting, paths, availability: { saved: '', direct: '', desktop: true }, blocked: false,
    onDocumentsChange: (evaluationId, update) => { if (evaluationId === '40') setDocuments(update); },
    refreshReadiness: () => invoke('run_diagnostics'),
  });
  return visible ? authoring.workspace : null;
}

beforeEach(() => vi.mocked(invoke).mockImplementation(async () => { throw new Error('Unexpected command'); }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.resetAllMocks(); });

test.each(['saved', 'direct'] as const)('%s authoring exports current drafts and retains edits after cancelled generation', async origin => {
  let rejectGeneration!: (error: unknown) => void;
  let generated = false;
  let cancellationFails = true;
  const clipboard = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  const print = vi.spyOn(window, 'print').mockImplementation(() => {
    const sheets = document.querySelectorAll('.cv-print-sheet');
    expect(sheets).toHaveLength(1);
    expect(sheets[0].textContent).toBe('Unsaved working CV');
  });
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents' || command === 'generate_documents_direct') {
      if (generated) return new Promise((_, reject) => { rejectGeneration = reject; });
      generated = true;
      return origin === 'saved' ? [savedCv, savedLetter] : [savedCv, savedLetter].map(({ kind, content }) => ({ kind, content }));
    }
    if (command === 'cancel_active_evaluation') {
      if (cancellationFails) { cancellationFails = false; throw new Error('SECRET'); }
      return undefined;
    }
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved={origin === 'saved'} />);
  fireEvent.click(screen.getByRole('button', { name: origin === 'saved' ? 'Generate both' : 'Generate tailored both' }));
  await screen.findByDisplayValue('# Original CV');
  const cvLabel = origin === 'saved' ? 'CV' : 'Tailored CV';
  const letterLabel = origin === 'saved' ? 'cover letter' : 'Tailored cover letter';
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '# Unsaved working CV' } });
  fireEvent.change(screen.getByLabelText(letterLabel), { target: { value: 'Unsaved letter' } });
  fireEvent.click(screen.getByRole('button', { name: 'Copy CV' }));
  await waitFor(() => expect(clipboard).toHaveBeenCalledWith('# Unsaved working CV'));
  fireEvent.click(screen.getByRole('button', { name: 'Copy cover letter' }));
  await waitFor(() => expect(clipboard).toHaveBeenCalledWith('Unsaved letter'));
  clipboard.mockRejectedValueOnce(new Error('SECRET'));
  fireEvent.click(screen.getByRole('button', { name: 'Copy CV' }));
  await screen.findByText('CV could not be copied. Select the text and copy it manually.');
  fireEvent.click(screen.getByRole('button', { name: 'Print / Save as PDF' }));
  expect(print).toHaveBeenCalledTimes(1);
  print.mockImplementationOnce(() => { throw new Error('SECRET'); });
  fireEvent.click(screen.getByRole('button', { name: 'Print / Save as PDF' }));
  expect(screen.getByText(/The print dialog could not open/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '   ' } });
  expect((screen.getByRole('button', { name: 'Print / Save as PDF' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '# Unsaved working CV' } });
  fireEvent.click(screen.getByRole('button', { name: origin === 'saved' ? 'Generate CV' : 'Generate tailored CV' }));
  fireEvent.click(await screen.findByRole('button', { name: origin === 'saved' ? 'Cancel generation' : 'Cancel tailoring' }));
  await screen.findByText('Cancellation could not be requested. Wait for the current terminal outcome, then retry.');
  fireEvent.click(screen.getByRole('button', { name: origin === 'saved' ? 'Cancel generation' : 'Cancel tailoring' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('cancel_active_evaluation'));
  await screen.findByText(origin === 'saved' ? 'Cancelling document generation...' : 'Cancelling document tailoring...');
  await act(async () => rejectGeneration({ code: 'cancelled', message: 'SECRET' }));
  await screen.findByText(origin === 'saved' ? 'Document generation cancelled. Existing content remains unchanged.' : 'Document tailoring cancelled. No drafts were created.');
  expect((screen.getByLabelText(cvLabel) as HTMLTextAreaElement).value).toBe('# Unsaved working CV');
  expect((screen.getByLabelText(letterLabel) as HTMLTextAreaElement).value).toBe('Unsaved letter');
  expect(screen.queryByRole('button', { name: /^Replace / })).toBeNull();
  expect(screen.queryByRole('button', { name: /^Cancel / })).toBeNull();
  expect(document.body.textContent).not.toContain('SECRET');
  expect(invoke).not.toHaveBeenCalledWith('save_generated_document', expect.anything());
  if (origin === 'direct') expect(screen.queryByRole('button', { name: 'Save CV' })).toBeNull();
});

test.each([
  ['saved', 'opencode_unavailable'], ['direct', 'opencode_unavailable'],
  ['saved', 'provider_error'], ['direct', 'provider_error'],
] as const)('%s authoring preserves drafts and requests readiness checks after %s', async (origin, code) => {
  let generated = false;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'run_diagnostics') return [];
    if (command === 'generate_documents' || command === 'generate_documents_direct') {
      if (generated) throw { code, message: 'SECRET' };
      generated = true;
      return origin === 'saved' ? [savedCv] : [{ kind: 'cv', content: '# Original CV' }];
    }
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved={origin === 'saved'} />);
  const generate = screen.getByRole('button', { name: origin === 'saved' ? 'Generate CV' : 'Generate tailored CV' });
  fireEvent.click(generate);
  await screen.findByDisplayValue('# Original CV');
  const label = origin === 'saved' ? 'CV' : 'Tailored CV';
  fireEvent.change(screen.getByLabelText(label), { target: { value: '# Keep this edit' } });
  fireEvent.click(generate);
  await screen.findByText(code === 'opencode_unavailable' ? /OpenCode could not be reached/ : /The OpenCode provider failed/);
  expect(invoke).toHaveBeenCalledWith('run_diagnostics');
  expect((screen.getByLabelText(label) as HTMLTextAreaElement).value).toBe('# Keep this edit');
  expect(screen.queryByRole('button', { name: /^Replace / })).toBeNull();
  expect((generate as HTMLButtonElement).disabled).toBe(false);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('saves edits separately from explicit replacement of frozen Evaluation documents', async () => {
  let saveFails = true;
  let replaceFails = true;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'save_generated_document') {
      if (saveFails) { saveFails = false; throw new Error('SECRET'); }
      return { ...savedCv, content: (args as { content: string }).content };
    }
    if (command === 'generate_documents') {
      if (!(args as { request: { replaceExisting: boolean } }).request.replaceExisting) throw { code: 'conflict', message: 'SECRET' };
      if (replaceFails) { replaceFails = false; throw new Error('SECRET'); }
      return [
        { ...savedCv, content: '# Replacement CV', generatedContent: '# Replacement CV' },
        { ...savedLetter, content: '# Replacement letter', generatedContent: '# Replacement letter' },
      ];
    }
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedCv, savedLetter]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Local edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  await screen.findByText('CV edits could not be saved. The local draft remains available.');
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Local edit');
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  await screen.findByText('CV edits saved.');
  expect(invoke).toHaveBeenCalledWith('save_generated_document', { evaluationId: '40', documentId: '42', content: '# Local edit' });
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Unsaved edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Generate both' }));
  await screen.findByText(/Existing generated content is protected/);
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cv', 'cover_letter'], replaceExisting: false } });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Unsaved edit');
  fireEvent.click(screen.getByRole('button', { name: 'Replace both' }));
  await screen.findByText('Generated Documents could not be replaced. Existing content remains unchanged.');
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Unsaved edit');
  expect((screen.getByLabelText('cover letter') as HTMLTextAreaElement).value).toBe('# Original letter');
  fireEvent.click(screen.getByRole('button', { name: 'Replace both' }));
  await screen.findByDisplayValue('# Replacement CV');
  expect(screen.getByDisplayValue('# Replacement letter')).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cv', 'cover_letter'], replaceExisting: true } });
  expect(screen.queryByRole('button', { name: 'Replace both' })).toBeNull();
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(true);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('keeps saved and direct edits separate and mounts only the visible CV print sheet', async () => {
  vi.mocked(invoke).mockResolvedValue([ { kind: 'cv', content: '# Tailored CV' }, { kind: 'cover_letter', content: '# Tailored letter' } ]);
  const view = render(<AuthoringDesk saved documents={[savedCv]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Saved-origin edit' } });
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" />);
  expect(screen.queryByLabelText('CV')).toBeNull();
  expect(document.querySelector('.cv-print-sheet')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Generate tailored both' }));
  await screen.findByDisplayValue('# Tailored CV');
  expect(invoke).toHaveBeenCalledWith('generate_documents_direct', { request: { posting: 'Frontend engineer', paths, kinds: ['cv', 'cover_letter'] } });
  fireEvent.change(screen.getByLabelText('Tailored CV'), { target: { value: '# Direct-origin edit' } });
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" visible={false} />);
  expect(document.querySelector('.cv-print-sheet')).toBeNull();
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" />);
  expect(document.querySelectorAll('.cv-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.cv-print-sheet')?.textContent).toBe('Direct-origin edit');
  view.rerender(<AuthoringDesk saved />);
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Saved-origin edit');
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(document.querySelectorAll('.cv-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.cv-print-sheet')?.textContent).toBe('Saved-origin edit');
  view.rerender(<AuthoringDesk saved posting="Another posting" />);
  expect(document.querySelector('.cv-print-sheet')).toBeNull();
  expect(screen.queryByText(/Tailored drafts ready/)).toBeNull();
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# Direct-origin edit');
  view.unmount();
  expect(document.querySelector('.cv-print-sheet')).toBeNull();
});

test('direct drafts stay bound to their posting across pending requests', async () => {
  let finish!: (documents: { kind: string; content: string }[]) => void;
  const pending = new Promise(resolve => { finish = resolve; });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'generate_documents_direct') return (args as { request: { posting: string } }).request.posting === 'First posting'
      ? [{ kind: 'cv', content: '# First CV' }] : pending;
    throw new Error('Unexpected command');
  });
  const view = render(<AuthoringDesk posting="First posting" />);
  fireEvent.click(screen.getByRole('button', { name: 'Generate tailored CV' }));
  await screen.findByDisplayValue('# First CV');
  fireEvent.change(screen.getByLabelText('Tailored CV'), { target: { value: '# First edit' } });
  view.rerender(<AuthoringDesk posting="Second posting" />);
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(screen.queryByText(/Tailored drafts ready/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Generate tailored CV' }));
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  view.rerender(<AuthoringDesk posting="Third posting" />);
  await act(async () => finish([{ kind: 'cv', content: '# Second CV' }]));
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(screen.queryByText(/Tailored drafts ready/)).toBeNull();
  expect(document.querySelector('.cv-print-sheet')).toBeNull();
  view.rerender(<AuthoringDesk posting="Second posting" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# Second CV');
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
});
