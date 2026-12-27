import { useState } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { looksGerman, useDocumentAuthoring, type DocumentGenerator, type GeneratedDocument } from './DocumentAuthoring';

const { invoke, preflight, catalog } = vi.hoisted(() => ({
  catalog: vi.fn<typeof import('@tauri-apps/api/core').invoke>(),
  invoke: vi.fn<typeof import('@tauri-apps/api/core').invoke>(),
  preflight: vi.fn<typeof import('@tauri-apps/api/core').invoke>(),
}));
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: Parameters<typeof invoke>) => (args[0] === 'opencode_models' ? catalog : args[0] === 'document_language_options' ? preflight : invoke)(...args),
}));
const paths = ['C:\\disposable\\cv.md'];
const savedCv: GeneratedDocument = { id: '42', kind: 'cv', content: '# Original CV', generatedContent: '# Original CV', updatedAt: 'now' };
const savedLetter: GeneratedDocument = { id: '43', kind: 'cover_letter', content: '# Original letter', generatedContent: '# Original letter', updatedAt: 'now' };
// generate_documents_direct returns the drafts with what went into them.
const directResult = (documents: unknown[], explanation: unknown = null) => ({ documents, explanation });

// The same interface as App: the caller supplies selection/readiness and owns
// the Evaluation aggregate; all authoring actions are exercised through the UI.
function AuthoringDesk({ saved = false, evaluationId = '40', posting = 'Rust engineer', visible = true, resettable = false, documents: initialDocuments = [],
  generator = 'algorithm', opencodeReady = true, runs, desktop = true, split = false }: {
  saved?: boolean; evaluationId?: string; posting?: string; visible?: boolean; resettable?: boolean; documents?: GeneratedDocument[];
  generator?: DocumentGenerator; opencodeReady?: boolean; runs?: { id: string; provider?: string; diagnostics?: { kind: string; content: number[] }[] }[]; desktop?: boolean; split?: boolean;
}) {
  const [documents, setDocuments] = useState<Record<string, GeneratedDocument[]>>({ [evaluationId]: initialDocuments });
  const authoring = useDocumentAuthoring({
    evaluation: saved ? { id: evaluationId, posting: 'Rust engineer', documents: documents[evaluationId] ?? initialDocuments, runs } : null,
    posting, paths, availability: { saved: '', direct: desktop ? '' : 'Desktop only', desktop, opencodeReady }, defaultGenerator: generator, blocked: false, split,
    onDocumentsChange: (id, update) => setDocuments(previous => ({ ...previous, [id]: update(previous[id] ?? initialDocuments) })),
    refreshReadiness: () => invoke('run_diagnostics'),
  });
  return <>{authoring.buildNotice}{visible && authoring.workspace}<button onClick={authoring.suggestCompany}>Leave posting field</button>{resettable && <>
    <button onClick={() => authoring.reset('saved')}>Reset saved authoring</button>
    <button onClick={() => authoring.reset()}>Reset all authoring</button>
  </>}</>;
}

beforeEach(() => {
  catalog.mockResolvedValue({ models: [{ id: 'test/demo', name: 'Demo', efforts: [] }], current: null });
  invoke.mockImplementation(async () => { throw new Error('Unexpected command'); });
  preflight.mockResolvedValue({ detected: 'english', selected: 'english', english: null, german: null });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.resetAllMocks(); });

async function clickGenerate(name: string) {
  const button = screen.getByRole<HTMLButtonElement>('button', { name });
  await waitFor(() => expect(button.disabled).toBe(false));
  fireEvent.click(button);
}

test('built-in language override blocks a missing CV inline without affecting OpenCode', async () => {
  const missing = 'No English Primary CV is set. Add one in Settings, or choose German. jobFinder does not translate documents.';
  preflight.mockResolvedValue({ detected: 'german', selected: 'german', english: missing, german: null });
  vi.mocked(invoke).mockImplementation(async name => {
    if (name === 'generate_documents_direct') return directResult([{ kind: 'cv', content: '# Deutscher Lebenslauf' }]);
    return {};
  });
  render(<AuthoringDesk posting="Wir suchen Entwickler für unsere Teams und für die Arbeit mit Rust." />);
  await screen.findByText('Detected from the posting.');
  const language = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Document Language' });
  const cv = screen.getByRole<HTMLButtonElement>('button', { name: 'Generate tailored CV' });
  expect(language.value).toBe('german');
  expect(cv.disabled).toBe(false);
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Generate tailored both' }).disabled).toBe(false);
  fireEvent.change(language, { target: { value: 'english' } });
  expect(screen.getByText(missing)).not.toBeNull();
  expect(cv.disabled).toBe(true);
  fireEvent.change(language, { target: { value: 'german' } });
  fireEvent.click(cv);
  await screen.findByDisplayValue('# Deutscher Lebenslauf');
  expect(invoke).toHaveBeenCalledWith('generate_documents_direct', { request: expect.objectContaining({ documentLanguage: 'german' }) });
  fireEvent.change(screen.getByRole('combobox', { name: 'Generator for this document' }), { target: { value: 'opencode' } });
  expect(screen.queryByRole('combobox', { name: 'Document Language' })).toBeNull();
  expect(cv.disabled).toBe(false);
});

test('built-in generation waits for the Primary CV preflight before allowing a click', async () => {
  let failCheck!: (error: Error) => void;
  preflight.mockImplementationOnce(async () => new Promise((_, reject) => { failCheck = reject; }));
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents_direct') return directResult([{ kind: 'cv', content: '# Built-in CV' }]);
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk />);
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Generate tailored CV' }).disabled).toBe(true);
  await waitFor(() => expect(preflight).toHaveBeenCalledWith('document_language_options', { posting: 'Rust engineer', evaluationId: undefined }));
  const cv = screen.getByRole<HTMLButtonElement>('button', { name: 'Generate tailored CV', description: /Checking posting language and Primary CVs/ });
  expect(cv.disabled).toBe(true);
  fireEvent.click(cv);
  expect(invoke).not.toHaveBeenCalledWith('generate_documents_direct', expect.anything());
  await act(async () => failCheck(new Error('native detail')));
  expect(screen.getByRole('button', { name: 'Generate tailored CV', description: 'Primary CV availability could not be checked.' })).toBe(cv);
  expect(cv.disabled).toBe(true);
  fireEvent.click(cv);
  expect(invoke).not.toHaveBeenCalledWith('generate_documents_direct', expect.anything());
  expect(screen.queryByText('native detail')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Recheck Primary CVs' }));
  await waitFor(() => expect(cv.disabled).toBe(false));
  fireEvent.click(cv);
  await screen.findByDisplayValue('# Built-in CV');
});

test('Replace describes the same Primary CV gate as Generate', async () => {
  const missing = 'No German Primary CV is set. Add one in Settings, or choose English.';
  preflight.mockResolvedValue({ detected: 'english', selected: 'english', english: null, german: missing });
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents') throw { code: 'document_exists' };
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedLetter]} />);
  await screen.findByText('Detected from the posting.');
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  await screen.findByRole('button', { name: 'Replace cover letter' });
  fireEvent.change(screen.getByRole('combobox', { name: 'Document Language' }), { target: { value: 'german' } });
  for (const name of ['Generate cover letter', 'Replace cover letter']) {
    expect(screen.getByRole<HTMLButtonElement>('button', { name, description: missing }).disabled).toBe(true);
  }
});

test.each(['direct', 'saved'] as const)('%s Short form is opt-in for one built-in CV request', async origin => {
  const saved = origin === 'saved';
  const command = saved ? 'generate_documents' : 'generate_documents_direct';
  vi.mocked(invoke).mockImplementation(async name => {
    if (name === command) throw { code: saved ? 'document_exists' : 'cancelled' };
    return {};
  });
  render(<AuthoringDesk saved={saved} />);
  const checkbox = () => screen.getByRole<HTMLInputElement>('checkbox', { name: 'Short form' });
  const generate = (kind: string) => clickGenerate(`Generate ${saved ? '' : 'tailored '}${kind}`);
  const request = (fields: object) => expect(invoke).toHaveBeenLastCalledWith(command, { request: expect.objectContaining(fields) });
  expect(checkbox().checked).toBe(false);
  fireEvent.click(checkbox());
  await generate('CV');
  request({ kinds: ['cv'], shortForm: true });
  expect(checkbox().checked).toBe(false);
  if (saved) {
    const replace = await screen.findByRole('button', { name: 'Replace CV' });
    fireEvent.click(checkbox());
    fireEvent.click(replace);
    request({ replaceExisting: true, shortForm: true });
    expect(checkbox().checked).toBe(false);
    await screen.findByText(/could not be generated/);
  } else {
    await screen.findByText(/Document tailoring cancelled/);
  }
  fireEvent.click(checkbox());
  await generate('cover letter');
  request({ kinds: ['cover_letter'] });
  expect(invoke).not.toHaveBeenLastCalledWith(command, { request: expect.objectContaining({ shortForm: expect.anything() }) });
  await screen.findByText(saved ? /Existing generated content is protected/ : /Document tailoring cancelled/);
  expect(checkbox().checked).toBe(false);
  fireEvent.change(screen.getByRole('combobox', { name: 'Generator for this document' }), { target: { value: 'opencode' } });
  expect(screen.queryByRole('checkbox', { name: 'Short form' })).toBeNull();
  await generate('both');
  request({ kinds: ['cv', 'cover_letter'], generator: 'opencode' });
  expect(invoke).not.toHaveBeenLastCalledWith(command, { request: expect.objectContaining({ shortForm: expect.anything() }) });
  await screen.findByText(saved ? /Existing generated content is protected/ : /Document tailoring cancelled/);
});

test.each(['saved', 'direct'] as const)('%s authoring previews and exports a cover letter without a CV', async origin => {
  vi.mocked(invoke).mockResolvedValue(directResult([{ kind: 'cover_letter', content: savedLetter.content }]));
  const printedSheets: (string | null)[][] = [];
  const print = vi.spyOn(window, 'print').mockImplementation(() => {
    printedSheets.push(Array.from(document.querySelectorAll('.document-print-sheet'), sheet => sheet.textContent));
  });
  render(<AuthoringDesk saved={origin === 'saved'} documents={[savedLetter]} />);
  if (origin === 'direct') {
    await clickGenerate('Generate tailored cover letter');
    await screen.findByDisplayValue(savedLetter.content);
  }
  const editor = screen.getByLabelText(origin === 'saved' ? 'cover letter' : 'Tailored cover letter');
  fireEvent.change(editor, { target: { value: '# Unsaved cover letter' } });
  expect(screen.getByRole('region', { name: 'cover letter page preview' }).textContent).toContain('Unsaved cover letter');
  expect(screen.queryByRole('region', { name: 'CV page preview' })).toBeNull();
  const button = screen.getByRole('button', { name: 'Print / Save as PDF' });
  fireEvent.click(button);
  expect(print).toHaveBeenCalledTimes(1);
  expect(printedSheets).toEqual([['Unsaved cover letter']]);
  expect(screen.getByRole('status').textContent).toContain('save your cover letter');
  expect(screen.getByRole('status').textContent).toContain(origin === 'saved' ? 'Save cover letter' : 'not saved in jobFinder');
  print.mockImplementationOnce(() => { throw new Error('SECRET'); });
  fireEvent.click(button);
  expect(screen.getByRole('status').textContent).toContain(`Your ${origin === 'direct' ? 'tailored ' : ''}cover letter is still available`);
  expect((editor as HTMLTextAreaElement).value).toBe('# Unsaved cover letter');
  expect(document.body.textContent).not.toContain('SECRET');
  fireEvent.change(editor, { target: { value: '   ' } });
  expect((button as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(button);
  expect(print).toHaveBeenCalledTimes(2);
  expect(invoke).not.toHaveBeenCalledWith('save_generated_document', expect.anything());
});

const feedback = { id: 'review-1', corrected: 'I build platforms.', summary: 'Corrected the verb.', suggestions: ['Consider a shorter greeting.'], status: 'No generator changes.' };
const applyButton = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Apply feedback' });
const letterEditor = (direct = false) => screen.getByRole<HTMLTextAreaElement>('textbox', { name: direct ? 'Tailored cover letter' : 'cover letter' });
function addComment(editor: HTMLTextAreaElement, quote: string, note: string) {
  const start = editor.value.indexOf(quote);
  expect(start).toBeGreaterThanOrEqual(0);
  editor.setSelectionRange(start, start + quote.length);
  fireEvent.click(screen.getByRole('button', { name: 'Add comment' }));
  const comment = screen.getByRole('textbox', { name: 'Comment 1' });
  expect(document.activeElement).toBe(comment);
  fireEvent.change(comment, { target: { value: note } });
}

test('switches model and effort after a provider limit, retaining comments and sharing the choice with generation', async () => {
  const models = [
    { id: 'demo/first', name: 'First', efforts: ['max'] },
    { id: 'other/second', name: 'Second', efforts: ['low', 'high'] },
  ];
  catalog.mockResolvedValue({ models, current: 'demo/first#max' });
  invoke.mockImplementation(async (command, args) => {
    if (command === 'apply_document_feedback') {
      if (args && 'model' in args && args.model === 'demo/first#max') return Promise.reject('Usage limit reached.');
      return feedback;
    }
    if (command === 'generate_documents') return [savedCv];
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedLetter]} />);
  const dialog = document.querySelector('dialog')!;
  dialog.showModal = () => { dialog.open = true; };
  dialog.close = () => { dialog.open = false; };
  await screen.findByRole('button', { name: /First · demo · Effort: max/ });
  addComment(letterEditor(), 'Original', 'Please reword');
  fireEvent.click(applyButton());
  await screen.findByText('Usage limit reached.');
  expect(invoke).toHaveBeenCalledWith('apply_document_feedback', expect.objectContaining({ model: 'demo/first#max' }));
  fireEvent.keyDown(window, { key: 'x', ctrlKey: true });
  fireEvent.keyDown(window, { key: 'm' });
  fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'other' } });
  expect(screen.queryByRole('radio', { name: /First/ })).toBeNull();
  fireEvent.click(screen.getByRole('radio', { name: /Second/ }));
  const effort = screen.getByRole<HTMLSelectElement>('combobox', { name: /Effort for Second/ });
  expect(Array.from(effort.options, option => option.value)).toEqual(['', 'low', 'high']);
  fireEvent.change(effort, { target: { value: 'high' } });
  const use = screen.getByRole<HTMLButtonElement>('button', { name: 'Use model' });
  await waitFor(() => expect(use.disabled).toBe(false));
  fireEvent.click(use);
  expect(screen.getByDisplayValue('Please reword')).toBeTruthy();
  fireEvent.click(applyButton());
  await screen.findByDisplayValue(feedback.corrected);
  expect(invoke).toHaveBeenCalledWith('apply_document_feedback', expect.objectContaining({ model: 'other/second#high' }));
  fireEvent.change(screen.getByLabelText('Generator for this document'), { target: { value: 'opencode' } });
  await clickGenerate('Generate CV');
  await screen.findByDisplayValue(savedCv.content);
  expect(invoke).toHaveBeenCalledWith('generate_documents', expect.objectContaining({ model: 'other/second#high' }));
  catalog.mockResolvedValue({ models: [models[0]], current: 'demo/first#max' });
  fireEvent.click(screen.getAllByRole('button', { name: /Second · other · Effort: high/ })[0]);
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Generate CV' }).disabled).toBe(true));
  fireEvent.click(screen.getByRole('button', { name: 'Follow OpenCode' }));
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Generate CV' }).disabled).toBe(false);
});

test('a direct review anchors comments in UTF-16, exports only text and applies a reversible correction', async () => {
  const original = '👋 Hello\nBuilding sites.\nEnclosure';
  const draft = 'Dear team 👋 Hello\nBuilding platforms.';
  const note = 'Use first person';
  const clipboard = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  const print = vi.spyOn(window, 'print').mockImplementation(() => {});
  invoke.mockImplementation(async command => {
    if (command === 'generate_documents_direct') return directResult([{ kind: 'cover_letter', content: original.replaceAll('\n', '\r\n') }]);
    if (command === 'apply_document_feedback') return feedback;
    throw new Error('Unexpected command');
  });
  const view = render(<AuthoringDesk />);
  await clickGenerate('Generate tailored cover letter');
  await screen.findByLabelText('Tailored cover letter');
  const editor = letterEditor(true);
  expect(applyButton().disabled).toBe(true);
  expect(screen.getByRole('button', { name: 'Apply feedback', description: /original letter, current draft, comments, job posting and supporting evidence to OpenCode/ })).toBeTruthy();
  addComment(editor, 'Building sites', note);
  for (const value of [`Dear team ${original}`, 'Dear team 👋 Hello\nBuilding sites.', draft]) {
    fireEvent.change(editor, { target: { value } });
  }
  view.rerender(<AuthoringDesk visible={false} />);
  view.rerender(<AuthoringDesk />);
  expect(document.querySelector('.review-highlights mark')?.textContent).toBe('Building platforms');
  expect(screen.getByDisplayValue(note)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Select passage 1' }));
  const start = draft.indexOf('Building');
  const end = draft.indexOf('.');
  expect([letterEditor(true).selectionStart, letterEditor(true).selectionEnd]).toEqual([start, end]);
  fireEvent.click(screen.getByRole('button', { name: 'Copy cover letter' }));
  await waitFor(() => expect(clipboard).toHaveBeenCalledWith(draft));
  fireEvent.click(screen.getByRole('button', { name: 'Print / Save as PDF' }));
  expect(print).toHaveBeenCalledOnce();
  const sheet = document.querySelector('.document-print-sheet')!;
  expect(sheet.textContent).toBe(draft);
  expect(sheet.querySelector('mark')).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith('apply_document_feedback', expect.anything());
  fireEvent.click(applyButton());
  expect(invoke).toHaveBeenCalledWith('apply_document_feedback', { request: {
    original, draft, posting: 'Rust engineer', paths, comments: [{ start, end, quote: 'Building platforms', note }],
  } });
  await screen.findByDisplayValue(feedback.corrected);
  expect(applyButton().disabled).toBe(true);
  expect(screen.getByText(feedback.summary)).toBeTruthy();
  expect(screen.getByText(feedback.status)).toBeTruthy();
  expect(screen.getByText(feedback.suggestions[0])).toBeTruthy();
  expect(sheet.textContent).toBe(feedback.corrected);
  const comparison = screen.getByText('Compare before and after').closest('details')!;
  expect(Array.from(comparison.querySelectorAll('pre'), item => item.textContent)).toEqual([draft, feedback.corrected]);
  expect(screen.queryByRole('button', { name: 'Save cover letter' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Undo correction' }));
  expect(letterEditor(true).value).toBe(draft);
  expect(screen.getByDisplayValue(note)).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('feedback_status', expect.anything());
});

test('saved letter edits and deletions use the generated baseline, then the correction; only Save persists', async () => {
  const letter = { ...savedLetter, content: 'My saved letter' };
  invoke.mockImplementation(async (command, args) => {
    if (command === 'apply_document_feedback') return feedback;
    if (command === 'save_generated_document') return { ...letter, content: (args as { content: string }).content };
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedCv, letter]} />);
  expect(screen.getAllByRole('button', { name: 'Add comment' })).toHaveLength(1);
  const save = screen.getByRole<HTMLButtonElement>('button', { name: 'Save cover letter' });
  fireEvent.change(letterEditor(), { target: { value: 'My letter' } });
  fireEvent.click(applyButton());
  const source = { evaluationId: '40', documentId: '43', posting: 'Rust engineer', comments: [] };
  expect(invoke).toHaveBeenCalledWith('apply_document_feedback', { request: { ...source, original: letter.generatedContent, draft: 'My letter' } });
  await screen.findByDisplayValue(feedback.corrected);
  expect(save.disabled).toBe(false);
  expect(invoke).not.toHaveBeenCalledWith('save_generated_document', expect.anything());
  fireEvent.click(save);
  await screen.findByText(/cover letter submitted edits saved/);
  expect(invoke).toHaveBeenCalledWith('save_generated_document', { evaluationId: '40', documentId: '43', content: feedback.corrected });
  expect(save.disabled).toBe(true);
  fireEvent.change(letterEditor(), { target: { value: 'I build.' } });
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Undo correction' }).disabled).toBe(true);
  fireEvent.click(applyButton());
  expect(invoke).toHaveBeenCalledWith('apply_document_feedback', { request: { ...source, original: feedback.corrected, draft: 'I build.' } });
  await waitFor(() => expect(letterEditor().value).toBe(feedback.corrected));
  expect(screen.getByDisplayValue(savedCv.content)).toBeTruthy();
});

test('deleting a commented passage retains its note for reattachment, not a stale quote', () => {
  render(<AuthoringDesk saved documents={[savedLetter]} />);
  const editor = letterEditor();
  fireEvent.click(screen.getByRole('button', { name: 'Add comment' }));
  expect(screen.getByRole('alert').textContent).toContain('Select a passage');
  addComment(editor, 'Original', 'Reword');
  fireEvent.change(editor, { target: { value: '#  letter' } });
  expect(applyButton().disabled).toBe(true);
  expect(screen.getByDisplayValue('Reword')).toBeTruthy();
  editor.setSelectionRange(3, 9);
  fireEvent.click(screen.getByRole('button', { name: 'Reattach comment 1' }));
  expect(document.querySelector('.review-highlights mark')?.textContent).toBe('letter');
  expect(applyButton().disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'Remove comment 1' }));
  expect(document.querySelector('.review-highlights mark')).toBeNull();
  expect(screen.queryByDisplayValue('Reword')).toBeNull();
});

test('a repeated passage follows the caret through insertion and deletion before the selected occurrence', async () => {
  const content = 'Team Team';
  invoke.mockImplementation(async command => {
    if (command === 'apply_document_feedback') return feedback;
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[{ ...savedLetter, content, generatedContent: content }]} />);
  const editor = letterEditor();
  addComment(editor, 'Team', 'Change only this one');
  fireEvent.change(editor, { target: { value: `Team ${content}`, selectionStart: 5, selectionEnd: 5 } });
  fireEvent.click(screen.getByRole('button', { name: 'Select passage 1' }));
  expect([editor.selectionStart, editor.selectionEnd]).toEqual([5, 9]);
  fireEvent.change(editor, { target: { value: content, selectionStart: 0, selectionEnd: 0 } });
  fireEvent.click(applyButton());
  expect(invoke).toHaveBeenCalledWith('apply_document_feedback', { request: expect.objectContaining({
    original: content, draft: content, comments: [{ start: 0, end: 4, quote: 'Team', note: 'Change only this one' }],
  }) });
  await screen.findByDisplayValue(feedback.corrected);
});

test('a comment made during regeneration stays with its passage; a fresh replacement clears the review', async () => {
  let finish!: (value: unknown) => void;
  invoke.mockImplementation(async command => {
    if (command === 'generate_documents_direct') return new Promise(resolve => { finish = resolve; });
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk generator="opencode" />);
  const generate = screen.getByRole('button', { name: 'Generate tailored cover letter' });
  const complete = (content: string) => act(async () => finish(directResult([{ kind: 'cover_letter', content }])));
  fireEvent.click(generate);
  await complete(savedLetter.content);
  fireEvent.click(generate);
  addComment(letterEditor(true), 'Original', 'Reword');
  await complete('Replacement');
  expect(letterEditor(true).value).toBe(savedLetter.content);
  expect(screen.getByDisplayValue('Reword')).toBeTruthy();
  fireEvent.click(generate);
  await complete('Fresh');
  expect(letterEditor(true).value).toBe('Fresh');
  expect(screen.queryByDisplayValue('Reword')).toBeNull();
  expect(applyButton().disabled).toBe(true);
});

test.each(['draft', 'comment', 'reset', 'failure', 'invalid'])('late feedback preserves newer work: %s', async outcome => {
  let finish!: (value: unknown) => void;
  let fail!: (error: unknown) => void;
  invoke.mockImplementation(async command => {
    if (command === 'apply_document_feedback') return new Promise((resolve, reject) => { finish = resolve; fail = reject; });
    throw new Error('Unexpected command');
  });
  const view = render(<AuthoringDesk saved resettable documents={[savedLetter]} opencodeReady={false} />);
  addComment(letterEditor(), 'Original', 'Reword');
  expect(applyButton().disabled).toBe(true);
  view.rerender(<AuthoringDesk saved resettable documents={[savedLetter]} />);
  fireEvent.click(applyButton());
  expect(applyButton().disabled).toBe(true);
  expect(screen.getByText(/Applying feedback with OpenCode/)).toBeTruthy();
  if (outcome === 'draft') fireEvent.change(letterEditor(), { target: { value: 'More edits' } });
  if (outcome === 'comment') fireEvent.change(screen.getByDisplayValue('Reword'), { target: { value: 'New comment' } });
  if (outcome === 'reset') fireEvent.click(screen.getByRole('button', { name: 'Reset saved authoring' }));
  await act(async () => {
    if (outcome === 'failure') fail(new Error('SECRET'));
    else finish(outcome === 'invalid' ? { ...feedback, corrected: ' ' } : feedback);
  });
  expect(letterEditor().value).toBe(outcome === 'draft' ? 'More edits' : savedLetter.content);
  expect(document.body.textContent).not.toContain('SECRET');
  expect(screen.queryByRole('button', { name: 'Undo correction' })).toBeNull();
  if (outcome === 'reset') {
    expect(screen.queryByText(feedback.summary)).toBeNull();
    expect(screen.queryByDisplayValue('Reword')).toBeNull();
  } else {
    expect(screen.getByDisplayValue(outcome === 'comment' ? 'New comment' : 'Reword')).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toMatch(/newer edits were kept|Feedback could not be applied/);
  }
});

test('only pending development work is polled and Learning History is notified at both stages', async () => {
  const changed = vi.fn();
  window.addEventListener('feedback-changed', changed);
  vi.useFakeTimers();
  try {
    let checks = 0;
    invoke.mockImplementation(async command => {
      if (command === 'apply_document_feedback') return { ...feedback, status: 'pending' };
      if (command === 'feedback_status') return ++checks === 1 ? 'pending' : 'Generator verified.';
      throw new Error('Unexpected command');
    });
    const desk = render(<AuthoringDesk saved documents={[savedLetter]} generator="opencode" />);
    fireEvent.change(letterEditor(), { target: { value: 'Edit' } });
    await act(async () => { fireEvent.click(applyButton()); });
    expect(letterEditor().value).toBe(feedback.corrected);
    expect(screen.getByText(/Development work in progress/)).toBeTruthy();
    expect(changed).toHaveBeenCalledOnce();
    fireEvent.change(letterEditor(), { target: { value: 'More edits' } });
    desk.rerender(<AuthoringDesk saved visible={false} generator="opencode" />);
    await act(async () => vi.advanceTimersByTimeAsync(4000));
    expect(invoke).toHaveBeenCalledWith('feedback_status', { id: feedback.id });
    expect(screen.getByText('Generator verified.')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    desk.rerender(<AuthoringDesk saved generator="opencode" />);
    expect(screen.getByText('Generator verified.')).toBeTruthy();
    expect(changed).toHaveBeenCalledTimes(2);
    await act(async () => vi.advanceTimersByTimeAsync(10000));
    expect(checks).toBe(2);
    expect(letterEditor().value).toBe('More edits');
  } finally {
    vi.useRealTimers();
    window.removeEventListener('feedback-changed', changed);
  }
});

test.each(['saved', 'direct'] as const)('%s authoring exports current drafts and retains edits after cancelled generation', async origin => {
  let rejectGeneration!: (error: unknown) => void;
  let generated = false;
  let cancellationFails = true;
  const clipboard = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  const printedSheets: (string | null)[][] = [];
  const print = vi.spyOn(window, 'print').mockImplementation(() => {
    printedSheets.push(Array.from(document.querySelectorAll('.document-print-sheet'), sheet => sheet.textContent));
  });
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents' || command === 'generate_documents_direct') {
      if (generated) return new Promise((_, reject) => { rejectGeneration = reject; });
      generated = true;
      return origin === 'saved' ? [savedCv, savedLetter] : directResult([savedCv, savedLetter].map(({ kind, content }) => ({ kind, content })));
    }
    if (command === 'cancel_active_evaluation') {
      if (cancellationFails) { cancellationFails = false; throw new Error('SECRET'); }
      return undefined;
    }
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved={origin === 'saved'} />);
  await clickGenerate(origin === 'saved' ? 'Generate both' : 'Generate tailored both');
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
  const cvPrint = within(screen.getByLabelText(cvLabel).closest('.generated-document')!).getByRole('button', { name: 'Print / Save as PDF' });
  const letterPrint = within(screen.getByLabelText(letterLabel).closest('.generated-document')!).getByRole('button', { name: 'Print / Save as PDF' });
  fireEvent.click(cvPrint);
  expect(print).toHaveBeenCalledTimes(1);
  fireEvent.click(letterPrint);
  expect(print).toHaveBeenCalledTimes(2);
  fireEvent.click(cvPrint);
  expect(print).toHaveBeenCalledTimes(3);
  expect(printedSheets).toEqual([['Unsaved working CV'], ['Unsaved letter'], ['Unsaved working CV']]);
  print.mockImplementationOnce(() => { throw new Error('SECRET'); });
  fireEvent.click(cvPrint);
  expect(screen.getByText(/The print dialog could not open/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '   ' } });
  expect((cvPrint as HTMLButtonElement).disabled).toBe(true);
  expect((letterPrint as HTMLButtonElement).disabled).toBe(false);
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '# Unsaved working CV' } });
  fireEvent.click(screen.getByRole('button', { name: origin === 'saved' ? 'Generate CV' : 'Generate tailored CV' }));
  expect((cvPrint as HTMLButtonElement).disabled).toBe(true);
  expect((letterPrint as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(await screen.findByRole('button', { name: origin === 'saved' ? 'Cancel generation' : 'Cancel tailoring' }));
  await screen.findByText('Cancellation could not be requested. Wait for the current terminal outcome, then retry.');
  fireEvent.click(screen.getByRole('button', { name: origin === 'saved' ? 'Cancel generation' : 'Cancel tailoring' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('cancel_active_evaluation'));
  await screen.findByText(origin === 'saved' ? 'Cancelling document generation...' : 'Cancelling document tailoring...');
  await act(async () => rejectGeneration({ code: 'cancelled', message: 'SECRET' }));
  await screen.findByText(origin === 'saved' ? 'Document generation cancelled. Existing content remains unchanged.' : 'Document tailoring cancelled. Existing drafts remain unchanged.');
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
      return origin === 'saved' ? [savedCv] : directResult([{ kind: 'cv', content: '# Original CV' }]);
    }
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved={origin === 'saved'} generator="opencode" />);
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

test.each([
  ['primary_cv_missing', 'Add an English Primary CV in Settings. The first career-material file is the Primary CV.'],
  ['primary_cv_unsupported', 'The Primary CV must be a Markdown (.md) or text (.txt) file. Convert it and select it first in Settings.'],
  ['primary_cv_encoding', 'The Primary CV is not valid UTF-8 text. Save it as UTF-8 Markdown or text, then retry.'],
  ['primary_cv_not_english', 'The Primary CV does not look English. Add an English Primary CV in Settings. jobFinder does not translate documents.'],
  ['no_requirements', 'No job requirements were found in the posting. Add a posting with a requirements or qualifications section.'],
  ['no_supported_requirements', 'No supported job requirements were available. Mark at least one requirement as met or partially met, or add a posting with a requirements section.'],
  ['invalid_report', "The accepted report's criteria could not be read. Reload the Evaluation and retry."],
] as const)('built-in %s shows the fixed native message and keeps drafts', async (code, message) => {
  for (const origin of ['saved', 'direct'] as const) {
    let generated = false;
    vi.mocked(invoke).mockImplementation(async command => {
      if (command === 'generate_documents' || command === 'generate_documents_direct') {
        if (generated) throw { code, message };
        generated = true;
        return origin === 'saved' ? [savedCv] : directResult([{ kind: 'cv', content: '# Original CV' }]);
      }
      throw new Error('Unexpected command');
    });
    const view = render(<AuthoringDesk saved={origin === 'saved'} generator="algorithm" opencodeReady={false} />);
    const generate = screen.getByRole('button', { name: origin === 'saved' ? 'Generate CV' : 'Generate tailored CV' });
    await clickGenerate(origin === 'saved' ? 'Generate CV' : 'Generate tailored CV');
    await screen.findByDisplayValue('# Original CV');
    const label = origin === 'saved' ? 'CV' : 'Tailored CV';
    fireEvent.change(screen.getByLabelText(label), { target: { value: '# Keep this edit' } });
    fireEvent.click(generate);
    expect((await screen.findByText(message)).getAttribute('role')).toBe('status');
    expect((screen.getByLabelText(label) as HTMLTextAreaElement).value).toBe('# Keep this edit');
    expect(invoke).not.toHaveBeenCalledWith('run_diagnostics');
    view.unmount();
    vi.mocked(invoke).mockClear();
  }
});

test.each(['saved', 'direct'] as const)('%s authoring gates on OpenCode readiness only when OpenCode generates', async origin => {
  const label = origin === 'saved' ? 'Generate CV' : 'Generate tailored CV';
  const gateText = origin === 'saved' ? 'Connect OpenCode to generate documents' : 'Connect OpenCode to tailor documents';
  const view = render(<AuthoringDesk saved={origin === 'saved'} generator="opencode" opencodeReady={false} />);
  const button = screen.getByRole('button', { name: label }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  expect(button.title).toBe(gateText);
  expect(screen.getByText(`${gateText}.`, { exact: false })).toBeTruthy();
  if (origin === 'saved') expect(screen.getByText(/^OpenCode is required only for documents\./)).toBeTruthy();
  view.rerender(<AuthoringDesk saved={origin === 'saved'} generator="algorithm" opencodeReady={false} />);
  await waitFor(() => expect(button.disabled).toBe(false));
  expect(button.title).toBe('');
  expect(screen.queryByText(gateText, { exact: false })).toBeNull();
  if (origin === 'saved') expect(screen.getByText(/^Documents are composed on this device from your Primary CV\./)).toBeTruthy();
});

test.each([
  ['local', 'Generated by the built-in generator (Run 42).'],
  ['opencode', 'Generated by OpenCode (Run 42).'],
  [undefined, 'Generated by Run 42.'],
  ['custom', 'Generated by Run 42.'],
])('a saved document names the generator of its Run: %s', (provider, text) => {
  render(<AuthoringDesk saved documents={[{ ...savedCv, generationRunId: '42' }]} runs={[{ id: '42', provider }]} />);
  expect(screen.getByText(text)).toBeTruthy();
});

const explanationOf = (cvLine: string, letterLine: string) => ({ version: 1, generator: 'algorithm', truncated: false,
  company: { name: 'Acme', role: null, focus: 'builds payment terminals', source: 'user', sourceUrl: null },
  coverLetter: { form: 'company_match', dropped: 0, lines: [{ text: letterLine, job: 'Engineer, Gamma AG', matched: 'company', requirement: null }] },
  cv: { requirements: [{ title: 'Rust systems experience', weight: 50, status: 'meets', eligible: true, evidence: [{ job: 'Engineer, Gamma AG', text: cvLine }] }] } });
const explanationPanel = (label: string) => within(screen.getByLabelText(label).closest('.generated-document')!).queryByText('What went into this document')?.closest('details');

test('saved documents show what went into them from the explanation their generation Run recorded', () => {
  const bytes = (value: unknown) => Array.from(new TextEncoder().encode(JSON.stringify(value)));
  const legacyLetter = { ...savedLetter, id: '44', generationRunId: '8' };
  render(<AuthoringDesk saved documents={[{ ...savedCv, generationRunId: '7' }, legacyLetter]} runs={[
    { id: '7', provider: 'local', diagnostics: [{ kind: 'document_explanation', content: bytes(explanationOf('Built Rust services.', 'Shipped terminal firmware.')) }] },
    // A Run from before explanations were recorded.
    { id: '8', provider: 'local', diagnostics: [] },
  ]} />);
  const cv = explanationPanel('CV')!;
  expect(cv.textContent).toContain('Rust systems experience (meets)Built Rust services. From: Engineer, Gamma AG.');
  expect(cv.textContent).not.toContain('Shipped terminal firmware.');
  expect(explanationPanel('cover letter')).toBeUndefined();
  cleanup();

  // The letter of the same Run shows the letter part; malformed content shows nothing.
  render(<AuthoringDesk saved documents={[{ ...savedLetter, generationRunId: '7' }, { ...savedCv, generationRunId: '9' }]} runs={[
    { id: '7', diagnostics: [{ kind: 'document_explanation', content: bytes(explanationOf('Built Rust services.', 'Shipped terminal firmware.')) }] },
    { id: '9', diagnostics: [{ kind: 'document_explanation', content: [0x7b, 0xff] }] },
  ]} />);
  const letter = explanationPanel('cover letter')!;
  expect(letter.textContent).toContain('What the company does: builds payment terminals (typed by you)');
  expect(letter.textContent).toContain('Shipped terminal firmware. From: Engineer, Gamma AG. Matches the company description.');
  expect(explanationPanel('CV')).toBeUndefined();
});

test('direct drafts keep the explanation of the generation that produced them', async () => {
  let second = false;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command !== 'generate_documents_direct') throw new Error('Unexpected command');
    const kinds = (args as { request: { kinds: string[] } }).request.kinds;
    const explanation = second ? explanationOf('Second CV line.', 'Second letter line.') : explanationOf('First CV line.', 'First letter line.');
    second = true;
    return directResult(kinds.map(kind => ({ kind, content: `# ${kind}` })), explanation);
  });
  render(<AuthoringDesk />);
  await clickGenerate('Generate tailored both');
  await screen.findByLabelText('Tailored CV');
  expect(explanationPanel('Tailored CV')!.textContent).toContain('First CV line.');
  expect(explanationPanel('Tailored cover letter')!.textContent).toContain('First letter line.');
  fireEvent.click(screen.getByRole('button', { name: 'Generate tailored CV' }));
  await waitFor(() => expect(explanationPanel('Tailored CV')!.textContent).toContain('Second CV line.'));
  expect(explanationPanel('Tailored cover letter')!.textContent).toContain('First letter line.');
});

test('direct drafts without an explanation show nothing about their inputs', async () => {
  vi.mocked(invoke).mockResolvedValue(directResult([{ kind: 'cv', content: '# Direct CV' }]));
  render(<AuthoringDesk />);
  await clickGenerate('Generate tailored CV');
  await screen.findByLabelText('Tailored CV');
  expect(explanationPanel('Tailored CV')).toBeUndefined();
});

test.each([
  ['algorithm', 'The built-in generator could not produce the document. Check the Primary CV in Settings, then retry.'],
  ['opencode', 'Check OpenCode readiness and the source boundary in Settings, then retry.'],
] as const)('an unclassified %s failure names the generator in its recovery', async (generator, recovery) => {
  vi.mocked(invoke).mockImplementation(async () => { throw { code: 'unknown', message: 'SECRET' }; });
  render(<AuthoringDesk saved documents={[savedCv]} generator={generator} />);
  await clickGenerate('Generate CV');
  await screen.findByText(`Generated Documents could not be generated. ${recovery} Existing content and drafts are preserved.`);
  expect(document.body.textContent).not.toContain('SECRET');
});

test.each([
  ['configuration', /Open Settings and save valid settings/],
  ['not_found', /Reload local history and choose an accepted Evaluation/],
  ['unavailable', /Check storage and the working directory in Settings/],
  ['session_only', /Connect Postgres and start a new Evaluation/],
  ['conflict', /Wait for active work to finish or reload an accepted Evaluation/],
  ['invalid', /could not be validated/],
  ['unknown', /could not be generated/],
] as const)('a deferred %s generation failure preserves edits without offering Replace', async (code, recovery) => {
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents') return new Promise((_, reject) => { fail = reject; });
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedCv]} />);
  await clickGenerate('Generate CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Keep pending edit' } });
  await act(async () => fail({ code, message: 'SECRET' }));
  expect(screen.queryByRole('button', { name: /^Replace / })).toBeNull();
  expect(screen.getByText(recovery)).toBeTruthy();
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Keep pending edit');
  expect((screen.getByRole('button', { name: 'Generate CV' }) as HTMLButtonElement).disabled).toBe(false);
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
      if (!(args as { request: { replaceExisting: boolean } }).request.replaceExisting) throw { code: 'document_exists', message: 'SECRET' };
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
  await screen.findByText('CV submitted edits saved. Any newer edits remain unsaved.');
  expect(invoke).toHaveBeenCalledWith('save_generated_document', { evaluationId: '40', documentId: '42', content: '# Local edit' });
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Unsaved edit' } });
  await clickGenerate('Generate both');
  await screen.findByText(/Existing generated content is protected/);
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cv', 'cover_letter'], replaceExisting: false, generator: 'algorithm' } });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Unsaved edit');
  fireEvent.click(screen.getByRole('button', { name: 'Replace both' }));
  await screen.findByText(/Generated Documents could not be generated/);
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Unsaved edit');
  expect((screen.getByLabelText('cover letter') as HTMLTextAreaElement).value).toBe('# Original letter');
  expect(screen.queryByRole('button', { name: 'Replace both' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Generate both' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Replace both' }));
  await screen.findByDisplayValue('# Replacement CV');
  expect(screen.getByDisplayValue('# Replacement letter')).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cv', 'cover_letter'], replaceExisting: true, generator: 'algorithm' } });
  expect(screen.queryByRole('button', { name: 'Replace both' })).toBeNull();
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(true);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('a pending save acknowledges only submitted content while newer edits stay editable and exportable', async () => {
  let finish!: (document: GeneratedDocument) => void;
  const clipboard = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  const print = vi.spyOn(window, 'print').mockImplementation(() => {});
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'save_generated_document') return new Promise<unknown>(resolve => { finish = resolve; });
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedCv]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Submitted CV' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  expect(invoke).toHaveBeenCalledWith('save_generated_document', { evaluationId: '40', documentId: '42', content: '# Submitted CV' });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).disabled).toBe(false);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Newer unsaved CV' } });
  await act(async () => finish({ ...savedCv, content: '# Submitted CV' }));
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Newer unsaved CV');
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(false);
  expect(screen.getByRole('region', { name: 'CV page preview' }).textContent).toContain('Newer unsaved CV');
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Newer unsaved CV');
  fireEvent.click(screen.getByRole('button', { name: 'Copy CV' }));
  await waitFor(() => expect(clipboard).toHaveBeenCalledWith('# Newer unsaved CV'));
  fireEvent.click(screen.getByRole('button', { name: 'Print / Save as PDF' }));
  expect(print).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  expect(invoke).toHaveBeenLastCalledWith('save_generated_document', { evaluationId: '40', documentId: '42', content: '# Newer unsaved CV' });
  await act(async () => finish({ ...savedCv, content: '# Newer unsaved CV' }));
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(true);
});

test.each(['success', 'failure'])('a late save %s stays with its document after Evaluation selection changes', async outcome => {
  let finish!: (document: GeneratedDocument) => void;
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'save_generated_document') return new Promise<unknown>((resolve, reject) => { finish = resolve; fail = reject; });
    throw new Error('Unexpected command');
  });
  const secondCv = { ...savedCv, id: '52', content: '# Second Evaluation CV' };
  const view = render(<AuthoringDesk saved documents={[savedCv, savedLetter]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Submitted CV' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# First Evaluation newer edit' } });
  fireEvent.change(screen.getByLabelText('cover letter'), { target: { value: 'Unsaved sibling letter' } });
  view.rerender(<AuthoringDesk saved evaluationId="50" documents={[secondCv]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Second Evaluation edit' } });
  await act(async () => {
    if (outcome === 'success') finish({ ...savedCv, content: '# Submitted CV' });
    else fail(new Error('SECRET'));
  });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Second Evaluation edit');
  expect(screen.queryByText(/submitted edits saved|edits could not be saved/)).toBeNull();
  view.rerender(<AuthoringDesk saved documents={[savedCv, savedLetter]} />);
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# First Evaluation newer edit');
  expect((screen.getByLabelText('cover letter') as HTMLTextAreaElement).value).toBe('Unsaved sibling letter');
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(false);
  expect(screen.getByText(outcome === 'success'
    ? 'CV submitted edits saved. Any newer edits remain unsaved.'
    : 'CV edits could not be saved. The local draft remains available.')).toBeTruthy();
  expect(document.body.textContent).not.toContain('SECRET');
});

test.each(['saved', 'direct'] as const)('successful %s generation retains edits made after generation started', async origin => {
  let finish!: (result: unknown) => void;
  let first = true;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents' || command === 'generate_documents_direct') {
      if (first) {
        first = false;
        if (origin === 'saved') throw { code: 'document_exists' };
        return directResult([savedCv, savedLetter]);
      }
      return new Promise<unknown>(resolve => { finish = resolve; });
    }
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved={origin === 'saved'} documents={[savedCv, savedLetter]} />);
  if (origin === 'direct') {
    await clickGenerate('Generate tailored both');
    await screen.findByDisplayValue('# Original CV');
  }
  const cvLabel = origin === 'saved' ? 'CV' : 'Tailored CV';
  const letterLabel = origin === 'saved' ? 'cover letter' : 'Tailored cover letter';
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '# Earlier edit' } });
  fireEvent.change(screen.getByLabelText(letterLabel), { target: { value: 'Keep sibling draft' } });
  await clickGenerate(origin === 'saved' ? 'Generate CV' : 'Generate tailored CV');
  if (origin === 'saved') fireEvent.click(await screen.findByRole('button', { name: 'Replace CV' }));
  fireEvent.change(screen.getByLabelText(cvLabel), { target: { value: '# Edit during generation' } });
  const regenerated = [{ ...savedCv, content: '# Regenerated CV', generatedContent: '# Regenerated CV' }];
  await act(async () => finish(origin === 'saved' ? regenerated : directResult(regenerated)));
  expect((screen.getByLabelText(cvLabel) as HTMLTextAreaElement).value).toBe('# Edit during generation');
  expect((screen.getByLabelText(letterLabel) as HTMLTextAreaElement).value).toBe('Keep sibling draft');
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Edit during generation');
});

test.each(['success', 'document_exists', 'provider_error'])('late generation %s and its recovery stay with the originating Evaluation', async outcome => {
  let finish!: (documents: GeneratedDocument[]) => void;
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'run_diagnostics') return [];
    if (command === 'generate_documents') return new Promise<unknown>((resolve, reject) => { finish = resolve; fail = reject; });
    throw new Error('Unexpected command');
  });
  const view = render(<AuthoringDesk generator="opencode" saved documents={[savedCv]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Originating edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  view.rerender(<AuthoringDesk generator="opencode" saved evaluationId="50" documents={[{ ...savedCv, id: '52', content: '# Other CV' }]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Other edit' } });
  expect(screen.queryByRole('button', { name: 'Cancel generation' })).toBeNull();
  expect(screen.queryByText('Generating from frozen snapshots...')).toBeNull();
  await act(async () => {
    if (outcome === 'success') finish([savedLetter]);
    else fail({ code: outcome, message: 'SECRET' });
  });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Other edit');
  expect(screen.queryByLabelText('cover letter')).toBeNull();
  expect(screen.queryByRole('button', { name: /^Replace / })).toBeNull();
  expect(screen.queryByText(/Generated Documents saved|Existing generated content is protected|The OpenCode provider failed/)).toBeNull();
  view.rerender(<AuthoringDesk generator="opencode" saved documents={[savedCv]} />);
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Originating edit');
  if (outcome === 'success') expect(screen.getByDisplayValue('# Original letter')).toBeTruthy();
  else if (outcome === 'document_exists') expect(screen.getByRole('button', { name: 'Replace cover letter' })).toBeTruthy();
  else expect(screen.getByText(/The OpenCode provider failed/)).toBeTruthy();
  expect(document.body.textContent).not.toContain('SECRET');
});

test.each(['saved', 'direct'] as const)('resetting %s authoring invalidates pending generation without releasing active work early', async origin => {
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents' || command === 'generate_documents_direct') return new Promise<unknown>(resolve => { finish = resolve; });
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved={origin === 'saved'} documents={[savedCv]} resettable />);
  const generateLabel = origin === 'saved' ? 'Generate cover letter' : 'Generate tailored CV';
  await clickGenerate(generateLabel);
  fireEvent.click(screen.getByRole('button', { name: origin === 'saved' ? 'Reset saved authoring' : 'Reset all authoring' }));
  expect((screen.getByRole('button', { name: generateLabel }) as HTMLButtonElement).disabled).toBe(true);
  await act(async () => finish(origin === 'saved' ? [savedLetter] : directResult([savedCv])));
  expect(screen.queryByLabelText(origin === 'saved' ? 'cover letter' : 'Tailored CV')).toBeNull();
  expect(screen.queryByText(/Generated Documents saved|Tailored drafts ready/)).toBeNull();
  await clickGenerate(generateLabel);
  await act(async () => finish(origin === 'saved' ? [savedLetter] : directResult([savedCv])));
  expect(screen.getByDisplayValue(origin === 'saved' ? '# Original letter' : '# Original CV')).toBeTruthy();
});

test.each(['success', 'failure'])('a save %s from before reset cannot acknowledge a newer authoring context', async outcome => {
  let finish!: (document: GeneratedDocument) => void;
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'save_generated_document') return new Promise<unknown>((resolve, reject) => { finish = resolve; fail = reject; });
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedCv]} resettable />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Old submitted edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  fireEvent.click(screen.getByRole('button', { name: 'Reset saved authoring' }));
  await act(async () => {
    if (outcome === 'success') finish({ ...savedCv, content: '# Old submitted edit' });
    else fail(new Error('SECRET'));
  });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Original CV');
  expect(screen.queryByText(/submitted edits saved|edits could not be saved/)).toBeNull();
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# New context edit' } });
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(false);
});

test('a late cancellation error cannot replace the notice for a newer generation', async () => {
  let failGeneration!: (error: unknown) => void;
  let finishGeneration!: (documents: GeneratedDocument[]) => void;
  let failCancellation!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'generate_documents') return new Promise<unknown>((resolve, reject) => { finishGeneration = resolve; failGeneration = reject; });
    if (command === 'cancel_active_evaluation') return new Promise((_, reject) => { failCancellation = reject; });
    throw new Error('Unexpected command');
  });
  render(<AuthoringDesk saved documents={[savedCv]} />);
  await clickGenerate('Generate cover letter');
  fireEvent.click(screen.getByRole('button', { name: 'Cancel generation' }));
  await act(async () => failGeneration({ code: 'cancelled' }));
  expect(screen.getByText('Document generation cancelled. Existing content remains unchanged.')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  await act(async () => failCancellation(new Error('SECRET')));
  expect(screen.getByText('Generating from frozen snapshots...')).toBeTruthy();
  expect(screen.queryByText(/Cancellation could not be requested/)).toBeNull();
  await act(async () => finishGeneration([savedLetter]));
  expect(screen.getByDisplayValue('# Original letter')).toBeTruthy();
});

test('a delayed copy notice cannot overwrite a newer generation outcome', async () => {
  let finishCopy!: () => void;
  const clipboard = vi.fn(() => new Promise<void>(resolve => { finishCopy = resolve; }));
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  vi.mocked(invoke).mockResolvedValue([savedLetter]);
  render(<AuthoringDesk saved documents={[savedCv]} />);
  fireEvent.click(screen.getByRole('button', { name: 'Copy CV' }));
  await clickGenerate('Generate cover letter');
  await screen.findByText(/Generated Documents saved/);
  await act(async () => finishCopy());
  expect(screen.getByText(/Generated Documents saved/)).toBeTruthy();
  expect(screen.queryByText('CV copied.')).toBeNull();
});

test('keeps saved and direct edits separate and mounts only the selected document print sheet', async () => {
  vi.mocked(invoke).mockResolvedValue(directResult([{ kind: 'cv', content: '# Tailored CV' }, { kind: 'cover_letter', content: '# Tailored letter' }]));
  const print = vi.spyOn(window, 'print').mockImplementation(() => {});
  const view = render(<AuthoringDesk saved documents={[savedCv]} />);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Saved-origin edit' } });
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" />);
  expect(screen.queryByLabelText('CV')).toBeNull();
  expect(document.querySelector('.document-print-sheet')).toBeNull();
  await clickGenerate('Generate tailored both');
  await screen.findByDisplayValue('# Tailored CV');
  expect(invoke).toHaveBeenCalledWith('generate_documents_direct', { request: { posting: 'Frontend engineer', paths, kinds: ['cv', 'cover_letter'], generator: 'algorithm' } });
  fireEvent.change(screen.getByLabelText('Tailored CV'), { target: { value: '# Direct-origin edit' } });
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" visible={false} />);
  expect(document.querySelector('.document-print-sheet')).toBeNull();
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" />);
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Direct-origin edit');
  const letterPrint = within(screen.getByLabelText('Tailored cover letter').closest('.generated-document')!).getByRole('button', { name: 'Print / Save as PDF' });
  fireEvent.click(letterPrint);
  expect(print).toHaveBeenCalledTimes(1);
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Tailored letter');
  view.rerender(<AuthoringDesk saved />);
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Saved-origin edit');
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Saved-origin edit');
  view.rerender(<AuthoringDesk saved posting="Another posting" />);
  expect(document.querySelector('.document-print-sheet')).toBeNull();
  expect(screen.queryByText(/Tailored drafts ready/)).toBeNull();
  view.rerender(<AuthoringDesk saved posting="Frontend engineer" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# Direct-origin edit');
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Tailored letter');
  view.unmount();
  expect(document.querySelector('.document-print-sheet')).toBeNull();
});

test('direct drafts stay bound to their posting across pending requests', async () => {
  let finish!: (result: unknown) => void;
  const pending = new Promise(resolve => { finish = resolve; });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'generate_documents_direct') return (args as { request: { posting: string } }).request.posting === 'First posting'
      ? directResult([{ kind: 'cv', content: '# First CV' }]) : pending;
    throw new Error('Unexpected command');
  });
  const view = render(<AuthoringDesk posting="First posting" />);
  await clickGenerate('Generate tailored CV');
  await screen.findByDisplayValue('# First CV');
  fireEvent.change(screen.getByLabelText('Tailored CV'), { target: { value: '# First edit' } });
  view.rerender(<AuthoringDesk posting="Second posting" />);
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(screen.queryByText(/Tailored drafts ready/)).toBeNull();
  await clickGenerate('Generate tailored CV');
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  view.rerender(<AuthoringDesk posting="Third posting" />);
  await act(async () => finish(directResult([{ kind: 'cv', content: '# Second CV' }])));
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(screen.queryByText(/Tailored drafts ready/)).toBeNull();
  expect(document.querySelector('.document-print-sheet')).toBeNull();
  view.rerender(<AuthoringDesk posting="Second posting" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# Second CV');
  fireEvent.change(screen.getByLabelText('Tailored CV'), { target: { value: '# Second edit' } });
  view.rerender(<AuthoringDesk posting="First posting" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# First edit');
  view.rerender(<AuthoringDesk posting="Second posting" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# Second edit');
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
});

test.each(['provider_error', 'cancelled'])('a late direct %s cannot change another posting or erase an earlier draft', async code => {
  let fail!: (error: unknown) => void;
  let first = true;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'run_diagnostics') return [];
    if (command === 'generate_documents_direct') {
      if (first) { first = false; return directResult([{ kind: 'cv', content: '# First posting CV' }]); }
      return new Promise((_, reject) => { fail = reject; });
    }
    throw new Error('Unexpected command');
  });
  const view = render(<AuthoringDesk generator="opencode" posting="First posting" />);
  fireEvent.click(screen.getByRole('button', { name: 'Generate tailored CV' }));
  await screen.findByDisplayValue('# First posting CV');
  fireEvent.change(screen.getByLabelText('Tailored CV'), { target: { value: '# Keep first edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Generate tailored CV' }));
  view.rerender(<AuthoringDesk generator="opencode" posting="Another posting" />);
  await act(async () => fail({ code, message: 'SECRET' }));
  expect(screen.queryByRole('status')).toBeNull();
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(document.querySelector('.document-print-sheet')).toBeNull();
  view.rerender(<AuthoringDesk generator="opencode" posting="First posting" />);
  expect((screen.getByLabelText('Tailored CV') as HTMLTextAreaElement).value).toBe('# Keep first edit');
  expect(screen.getByText(code === 'provider_error' ? /The OpenCode provider failed/ : /Document tailoring cancelled/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: /^Replace / })).toBeNull();
  expect(document.body.textContent).not.toContain('SECRET');
});

test.each(['saved', 'direct'] as const)('%s authoring sends the generator chosen for this document without saving it', async origin => {
  const command = origin === 'saved' ? 'generate_documents' : 'generate_documents_direct';
  vi.mocked(invoke).mockImplementation(async name => {
    if (name === command) return origin === 'saved' ? [savedCv] : directResult([{ kind: 'cv', content: '# Original CV' }]);
    throw new Error('Unexpected command');
  });
  const storage = vi.spyOn(Storage.prototype, 'setItem');
  render(<AuthoringDesk saved={origin === 'saved'} generator="algorithm" />);
  const select = screen.getByRole('combobox', { name: 'Generator for this document' }) as HTMLSelectElement;
  expect(Array.from(select.options, option => [option.value, option.text])).toEqual([['algorithm', 'Built-in (on this device)'], ['opencode', 'OpenCode']]);
  expect(select.value).toBe('algorithm');
  const generate = screen.getByRole('button', { name: origin === 'saved' ? 'Generate CV' : 'Generate tailored CV' });
  const request = (generator: string) => origin === 'saved'
    ? { request: { evaluationId: '40', kinds: ['cv'], replaceExisting: false, generator } }
    : { request: { posting: 'Rust engineer', paths, kinds: ['cv'], generator } };
  await clickGenerate(origin === 'saved' ? 'Generate CV' : 'Generate tailored CV');
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request('algorithm')));
  await screen.findByDisplayValue('# Original CV');
  fireEvent.change(select, { target: { value: 'opencode' } });
  fireEvent.click(generate);
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request('opencode')));
  await waitFor(() => expect((generate as HTMLButtonElement).disabled).toBe(false));
  expect(select.value).toBe('opencode');
  expect(storage).not.toHaveBeenCalled();
});

test.each(['saved', 'direct'] as const)('%s authoring gates an OpenCode choice on its readiness and lifts the gate when switched back', async origin => {
  render(<AuthoringDesk saved={origin === 'saved'} generator="algorithm" opencodeReady={false} />);
  const select = screen.getByRole('combobox', { name: 'Generator for this document' });
  const generate = screen.getByRole('button', { name: origin === 'saved' ? 'Generate CV' : 'Generate tailored CV' }) as HTMLButtonElement;
  const gateText = origin === 'saved' ? 'Connect OpenCode to generate documents' : 'Connect OpenCode to tailor documents';
  await waitFor(() => expect(generate.disabled).toBe(false));
  fireEvent.change(select, { target: { value: 'opencode' } });
  expect(generate.disabled).toBe(true);
  expect(generate.title).toBe(gateText);
  expect(screen.getByText(gateText, { exact: false })).toBeTruthy();
  fireEvent.change(select, { target: { value: 'algorithm' } });
  await waitFor(() => expect(generate.disabled).toBe(false));
  expect(generate.title).toBe('');
  expect(screen.queryByText(gateText, { exact: false })).toBeNull();
});

test('the generator choice returns to the default for a new Evaluation and after reset', () => {
  const view = render(<AuthoringDesk saved generator="algorithm" resettable />);
  const choice = () => (screen.getByRole('combobox', { name: 'Generator for this document' }) as HTMLSelectElement).value;
  fireEvent.change(screen.getByRole('combobox', { name: 'Generator for this document' }), { target: { value: 'opencode' } });
  expect(choice()).toBe('opencode');
  view.rerender(<AuthoringDesk saved evaluationId="50" generator="algorithm" resettable />);
  expect(choice()).toBe('algorithm');
  view.rerender(<AuthoringDesk saved generator="algorithm" resettable />);
  expect(choice()).toBe('opencode');
  fireEvent.click(screen.getByRole('button', { name: 'Reset saved authoring' }));
  expect(choice()).toBe('algorithm');
  view.rerender(<AuthoringDesk saved generator="opencode" resettable />);
  expect(choice()).toBe('opencode');
});

test.each([true, false])('a built-in failure suggests OpenCode only when it is ready: %s', async opencodeReady => {
  const message = 'The Primary CV does not look English. Add an English Primary CV in Settings. jobFinder does not translate documents.';
  vi.mocked(invoke).mockImplementation(async () => { throw { code: 'primary_cv_not_english', message }; });
  render(<AuthoringDesk saved documents={[savedCv]} generator="algorithm" opencodeReady={opencodeReady} />);
  await clickGenerate('Generate CV');
  await screen.findByText(opencodeReady ? `${message} You can switch the generator to OpenCode for this document.` : message);
});

// Company details for the cover letter (plan step 10).
const contoso = { name: 'Contoso', role: 'Data Engineer', focus: 'builds analytics for retailers', sourceText: 'Contoso builds analytics for retailers.', germanSection: false, websiteCandidates: [] };
function mockCompany(suggestions: Record<string, unknown>[], documents: (origin: 'saved' | 'direct') => unknown = origin => origin === 'saved' ? [savedLetter] : directResult([{ kind: 'cover_letter', content: savedLetter.content }])) {
  let call = 0;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'suggest_company_context') return suggestions[Math.min(call++, suggestions.length - 1)];
    if (command === 'generate_documents') return documents('saved');
    if (command === 'generate_documents_direct') return documents('direct');
    throw new Error('Unexpected command');
  });
}
const field = (name: string) => screen.getByRole('textbox', { name }) as HTMLInputElement;
const suggestionCalls = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'suggest_company_context');

test.each(['saved', 'direct'] as const)('%s authoring prefills editable company details and sends the confirmed values', async origin => {
  mockCompany([contoso, { ...contoso, name: 'Fabrikam', role: 'Analyst', focus: 'sells tea' }]);
  const storage = vi.spyOn(Storage.prototype, 'setItem');
  render(<AuthoringDesk saved={origin === 'saved'} />);
  expect(screen.getByRole('group', { name: 'Company details for the cover letter' })).toBeTruthy();
  // A saved Evaluation is filled when its panel opens; the direct path when the posting field is left.
  if (origin === 'direct') {
    expect(suggestionCalls()).toEqual([]);
    fireEvent.click(screen.getByRole('button', { name: 'Leave posting field' }));
  }
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  expect(suggestionCalls()).toEqual([['suggest_company_context', { posting: 'Rust engineer' }]]);
  expect(field('Role').value).toBe('Data Engineer');
  expect(field('What the company does').value).toBe('builds analytics for retailers');
  expect(screen.getByText('Contoso …')).toBeTruthy();
  expect(screen.getByText('The letter will say: Contoso builds analytics for retailers.')).toBeTruthy();
  const command = origin === 'saved' ? 'generate_documents' : 'generate_documents_direct';
  const request = (kinds: string[], company?: object) => origin === 'saved'
    ? { request: { evaluationId: '40', kinds, replaceExisting: false, generator: 'algorithm', ...(company ? { company } : {}) } }
    : { request: { posting: 'Rust engineer', paths, kinds, generator: 'algorithm', ...(company ? { company } : {}) } };
  const letter = screen.getByRole('button', { name: origin === 'saved' ? 'Generate cover letter' : 'Generate tailored cover letter' });
  await clickGenerate(origin === 'saved' ? 'Generate cover letter' : 'Generate tailored cover letter');
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request(['cover_letter'], { name: 'Contoso', role: 'Data Engineer', focus: 'builds analytics for retailers', source: 'posting' })));
  await waitFor(() => expect((letter as HTMLButtonElement).disabled).toBe(false));

  // Edited fields survive a later suggestion; untouched ones take it.
  fireEvent.change(field('Company'), { target: { value: '  Contoso Ltd ' } });
  fireEvent.change(field('What the company does'), { target: { value: 'runs data platforms for shops.' } });
  fireEvent.click(screen.getByRole('button', { name: 'Fill from posting' }));
  await waitFor(() => expect(field('Role').value).toBe('Analyst'));
  expect(field('Company').value).toBe('  Contoso Ltd ');
  expect(field('What the company does').value).toBe('runs data platforms for shops.');
  expect(screen.getByText('The letter will say: Contoso Ltd runs data platforms for shops.')).toBeTruthy();
  fireEvent.click(letter);
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request(['cover_letter'], { name: 'Contoso Ltd', role: 'Analyst', focus: 'runs data platforms for shops', source: 'user' })));
  await waitFor(() => expect((letter as HTMLButtonElement).disabled).toBe(false));
  // A CV does not use the company details, so they are not sent with it.
  await clickGenerate(origin === 'saved' ? 'Generate CV' : 'Generate tailored CV');
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request(['cv'])));
  expect(storage).not.toHaveBeenCalled();
});

test('an empty suggestion explains what is missing and still allows a neutral letter', async () => {
  mockCompany([{ name: '', role: '', focus: '', sourceText: '', germanSection: false, websiteCandidates: [] }]);
  render(<AuthoringDesk saved />);
  await screen.findByText('No company description was found in the posting. Type one, look up the company website, or generate a neutral letter without it.');
  expect(field('What the company does').disabled).toBe(true);
  expect(screen.getByText(/Enter the company name first/)).toBeTruthy();
  expect(screen.queryByText(/The letter will say/)).toBeNull();
  await clickGenerate('Generate cover letter');
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith('generate_documents',
    { request: { evaluationId: '40', kinds: ['cover_letter'], replaceExisting: false, generator: 'algorithm' } }));
  // Whatever is filled in is sent; empty values are left out.
  fireEvent.change(field('Role'), { target: { value: 'Data Engineer' } });
  await waitFor(() => expect((screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith('generate_documents',
    { request: { evaluationId: '40', kinds: ['cover_letter'], replaceExisting: false, generator: 'algorithm', company: { role: 'Data Engineer' } } }));
});

test('a German excerpt is not sent until the applicant confirms it', async () => {
  const germanExcerpt = 'Wir entwickeln Software für Unternehmen.';
  preflight.mockResolvedValue({ detected: 'german', selected: 'german', english: null, german: null });
  mockCompany([{ ...contoso, name: '', focus: '', germanSection: true, germanExcerpt }]);
  render(<AuthoringDesk saved />);
  await screen.findByRole('button', { name: 'Use German excerpt' });
  await clickGenerate('Generate cover letter');
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: expect.objectContaining({
    company: { role: contoso.role },
  }) });
  const confirm = screen.getByRole<HTMLButtonElement>('button', { name: 'Use German excerpt' });
  await waitFor(() => expect(confirm.disabled).toBe(false));
  fireEvent.click(confirm);
  expect(screen.getByRole('button', { name: 'Remove German excerpt' })).toBeTruthy();
  await clickGenerate('Generate cover letter');
  expect(invoke).toHaveBeenLastCalledWith('generate_documents', { request: expect.objectContaining({
    company: { role: contoso.role, focus: germanExcerpt, source: 'posting_german_excerpt' },
  }) });
  const language = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Document Language' });
  await waitFor(() => expect(language.disabled).toBe(false));
  fireEvent.change(language, { target: { value: 'english' } });
  expect(screen.queryByRole('button', { name: 'Use German excerpt' })).toBeNull();
  await clickGenerate('Generate cover letter');
  expect(invoke).toHaveBeenLastCalledWith('generate_documents', { request: expect.objectContaining({
    company: { role: contoso.role },
  }) });
});

test('posting text without a phrase is shown read-only, and a German section notes the English letter', async () => {
  mockCompany([{ ...contoso, focus: '', sourceText: 'Über uns: Contoso ist ein Handelsunternehmen.', germanSection: true }]);
  render(<AuthoringDesk saved />);
  await screen.findByText('From the posting:');
  expect(screen.getByText('Über uns: Contoso ist ein Handelsunternehmen.').tagName).toBe('BLOCKQUOTE');
  expect(screen.getByText('English is selected for this letter.')).toBeTruthy();
  expect(screen.queryByText(/No company description was found/)).toBeNull();
  expect(field('What the company does').value).toBe('');
  expect(field('What the company does').disabled).toBe(false);
});

test.each([
  ['Softwareentwickler – KI / Automationen / interne Tools', true],
  ['Softwareentwickler (m/w/d)', true],
  ['Fachinformatiker für Anwendungsentwicklung', true],
  ['Projektleiter IT', true],
  ['Werkstudent Data Science', true],
  ['entwickelt Software für Gebäudedienstleister', true],
  ['Data Engineer (m/w/d)', true],
  ['Software Developer', false],
  ['Data Engineer – AI and Automation', false],
  ['Senior Engineer (Remote)', false],
  ['builds analytics for retailers', false],
  ['Product Manager', false],
  ['', false],
])('looksGerman(%j) is %s', (value, expected) => {
  expect(looksGerman(value)).toBe(expected);
});

const germanHint = 'This looks German. English is selected for this letter; edit the wording to English if needed.';
test('a German-looking role or company phrase shows an advisory hint that never blocks the letter', async () => {
  mockCompany([{ ...contoso, name: 'InnoSolv GmbH', role: 'Softwareentwickler – KI / Automationen / interne Tools', germanSection: true }]);
  render(<AuthoringDesk saved />);
  await waitFor(() => expect(field('Role').value).toBe('Softwareentwickler – KI / Automationen / interne Tools'));
  const hint = screen.getByText(germanHint);
  expect(hint.id).toBe('company-role-german');
  expect(field('Role').getAttribute('aria-describedby')).toBe('company-role-german');
  expect(field('Role').getAttribute('aria-invalid')).toBe('false');
  // The Company field never shows it: "GmbH" is part of the name.
  expect(field('Company').getAttribute('aria-describedby')).toBeNull();
  const letter = screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement;
  await screen.findByText('Detected from the posting.');
  expect(letter.disabled).toBe(false);
  fireEvent.change(field('Role'), { target: { value: 'Software Developer' } });
  expect(screen.queryByText(germanHint)).toBeNull();
  expect(field('Role').getAttribute('aria-describedby')).toBeNull();

  // The company phrase gets its own hint, next to any error.
  fireEvent.change(field('What the company does'), { target: { value: 'entwickelt Software für Gebäudedienstleister' } });
  expect(screen.getByText(germanHint).id).toBe('company-focus-german');
  expect(field('What the company does').getAttribute('aria-describedby')).toBe('company-focus-german');
  expect(letter.disabled).toBe(false);
  fireEvent.change(field('What the company does'), { target: { value: 'we build Software für Gebäude' } });
  expect(field('What the company does').getAttribute('aria-describedby')).toBe('company-focus-error company-focus-german');
  // Back to the suggested phrase, so its source is the posting again.
  fireEvent.change(field('What the company does'), { target: { value: 'builds analytics for retailers' } });
  expect(screen.queryByText(germanHint)).toBeNull();
  fireEvent.click(letter);
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cover_letter'], replaceExisting: false, generator: 'algorithm',
    company: { name: 'InnoSolv GmbH', role: 'Software Developer', focus: 'builds analytics for retailers', source: 'posting' } } }));
});

test('invalid company details show fixed messages and block only cover letters', async () => {
  mockCompany([contoso]);
  render(<AuthoringDesk saved />);
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  await screen.findByText('Detected from the posting.');
  const letter = screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement;
  const both = screen.getByRole('button', { name: 'Generate both' }) as HTMLButtonElement;
  const cv = screen.getByRole('button', { name: 'Generate CV' }) as HTMLButtonElement;
  for (const [name, value, message] of [
    ['Company', '<b>Contoso</b>', /^Company: use at most 120 characters/],
    ['Company', 'Contoso &amp; Co', /^Company: use at most 120 characters/],
    ['Role', 'x'.repeat(121), /^Role: use at most 120 characters/],
    ['What the company does', 'we build analytics', /third person/],
    ['What the company does', 'builds https://contoso.example', /leave out links/],
    ['What the company does', 'builds [analytics](x)', /^What the company does: use at most 200 characters/],
  ] as const) {
    const before = field(name).value;
    fireEvent.change(field(name), { target: { value } });
    expect(screen.getByText(message)).toBeTruthy();
    expect(field(name).getAttribute('aria-invalid')).toBe('true');
    expect(letter.disabled).toBe(true);
    expect(both.disabled).toBe(true);
    expect(cv.disabled).toBe(false);
    expect(screen.queryByText(/The letter will say/)).toBeNull();
    fireEvent.click(letter);
    fireEvent.change(field(name), { target: { value: before } });
    expect(letter.disabled).toBe(false);
  }
  expect(invoke).not.toHaveBeenCalledWith('generate_documents', expect.anything());
});

test('split authoring applies company details and Short form only to the selected outputs', async () => {
  vi.mocked(invoke).mockResolvedValue(directResult([{ kind: 'cv', content: savedCv.content }]));
  render(<AuthoringDesk split />);
  const output = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Output' });
  expect(Array.from(output.options, option => option.text)).toEqual(['CV + cover letter', 'CV', 'Cover letter']);
  expect(output.value).toBe('both');
  await screen.findByText('Detected from the posting.');

  const company = 'Company details';
  const generate = 'Generate';
  fireEvent.click(screen.getByText(company, { selector: 'summary' }));
  fireEvent.change(field('Role'), { target: { value: '<b>Engineer</b>' } });
  expect(screen.getByRole<HTMLButtonElement>('button', { name: generate, description: 'Check Company details before generating a cover letter.' }).disabled).toBe(true);

  fireEvent.change(output, { target: { value: 'cover_letter' } });
  expect(screen.queryByLabelText('Short form')).toBeNull();
  const button = screen.getByRole<HTMLButtonElement>('button', { name: generate });
  expect(button.disabled).toBe(true);
  fireEvent.click(button);
  expect(invoke).not.toHaveBeenCalledWith('generate_documents_direct', expect.anything());

  fireEvent.change(output, { target: { value: 'cv' } });
  expect(screen.queryByText(company, { selector: 'summary' })).toBeNull();
  fireEvent.click(screen.getByText('Tailoring options', { selector: 'summary' }));
  fireEvent.click(screen.getByRole('checkbox', { name: 'Short form' }));
  await clickGenerate(generate);
  expect(invoke).toHaveBeenLastCalledWith('generate_documents_direct', {
    request: { posting: 'Rust engineer', paths, kinds: ['cv'], generator: 'algorithm', shortForm: true },
  });
  await screen.findByRole('button', { name: 'Open CV' });
  expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Short form' }).checked).toBe(false);
  fireEvent.change(output, { target: { value: 'both' } });
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Replace selected' }).disabled).toBe(true);
});

test('company details belong to one Evaluation and are cleared by reset', async () => {
  mockCompany([contoso, { ...contoso, name: 'Fabrikam' }, contoso]);
  const view = render(<AuthoringDesk saved resettable />);
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  fireEvent.change(field('Role'), { target: { value: 'Platform Lead' } });
  view.rerender(<AuthoringDesk saved evaluationId="50" resettable />);
  await waitFor(() => expect(field('Company').value).toBe('Fabrikam'));
  expect(field('Role').value).toBe('Data Engineer');
  fireEvent.click(screen.getByRole('button', { name: 'Reset saved authoring' }));
  await waitFor(() => expect(suggestionCalls()).toHaveLength(3));
  view.rerender(<AuthoringDesk saved resettable />);
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  expect(field('Role').value).toBe('Data Engineer');
});

test('without native calls the fields stay usable and no suggestion is requested', () => {
  vi.mocked(invoke).mockImplementation(async () => { throw new Error('Unexpected command'); });
  render(<AuthoringDesk saved desktop={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Leave posting field' }));
  expect((screen.getByRole('button', { name: 'Fill from posting' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(field('Company'), { target: { value: 'Contoso' } });
  fireEvent.change(field('What the company does'), { target: { value: 'builds analytics' } });
  expect(screen.getByText('The letter will say: Contoso builds analytics.')).toBeTruthy();
  expect(suggestionCalls()).toEqual([]);
  fireEvent.change(field('Company website'), { target: { value: 'contoso.com' } });
  expect((screen.getByRole('button', { name: 'Fetch description from contoso.com' }) as HTMLButtonElement).disabled).toBe(true);
});

// Website lookup (plan step 14): only on a click that names the host; the result is an editable suggestion.
const contosoSite = { name: 'Contoso Health', focus: 'builds clinic software', sourceText: 'Contoso Health builds clinic software for hospitals.', sourceUrl: 'https://www.contoso-health.com/about' };
function mockWebsite(suggestion: Record<string, unknown>, lookup: (url: string) => Promise<unknown>) {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'suggest_company_context') return suggestion;
    if (command === 'fetch_company_description') return lookup((args as { url: string }).url);
    if (command === 'generate_documents') return [savedLetter];
    if (command === 'generate_documents_direct') return directResult([{ kind: 'cover_letter', content: savedLetter.content }]);
    if (command === 'cancel_active_evaluation') return undefined;
    throw new Error('Unexpected command');
  });
}
const lookups = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'fetch_company_description');
const fetchButton = (host?: string) => screen.getByRole('button', { name: host ? `Fetch description from ${host}` : 'Fetch description from the website' }) as HTMLButtonElement;

test.each(['saved', 'direct'] as const)('%s authoring fetches a website only on a click and sends its description as a website source', async origin => {
  mockWebsite({ ...contoso, name: '', focus: '', sourceText: '', websiteCandidates: ['contoso-health.com', 'contoso.com'] }, async () => contosoSite);
  render(<AuthoringDesk saved={origin === 'saved'} />);
  if (origin === 'direct') fireEvent.click(screen.getByRole('button', { name: 'Leave posting field' }));
  await waitFor(() => expect(field('Role').value).toBe('Data Engineer'));
  expect(fetchButton().disabled).toBe(true);
  // Choosing a candidate, typing, pasting and leaving the field never start a lookup.
  const links = screen.getByRole('group', { name: 'Links in the posting' });
  fireEvent.click(within(links).getByRole('button', { name: 'contoso.com' }));
  expect(field('Company website').value).toBe('contoso.com');
  fireEvent.change(field('Company website'), { target: { value: 'https://intranet' } });
  fireEvent.paste(field('Company website'));
  fireEvent.blur(field('Company website'));
  expect(fetchButton('intranet').disabled).toBe(false);
  fireEvent.click(within(links).getByRole('button', { name: 'contoso-health.com' }));
  expect(screen.getByText('jobFinder requests the public page at contoso-health.com. No career text and no posting text is sent.')).toBeTruthy();
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)); });
  expect(lookups()).toEqual([]);

  fireEvent.click(fetchButton('contoso-health.com'));
  await waitFor(() => expect(field('What the company does').value).toBe('builds clinic software'));
  expect(lookups()).toEqual([['fetch_company_description', { url: 'contoso-health.com' }]]);
  expect(field('Company').value).toBe('Contoso Health');
  expect(screen.getByText('From www.contoso-health.com:')).toBeTruthy();
  expect(screen.getByText(contosoSite.sourceText).tagName).toBe('BLOCKQUOTE');
  expect(screen.getByText('The letter will say: Contoso Health builds clinic software.')).toBeTruthy();

  const command = origin === 'saved' ? 'generate_documents' : 'generate_documents_direct';
  const request = (company: object) => origin === 'saved'
    ? { request: { evaluationId: '40', kinds: ['cover_letter'], replaceExisting: false, generator: 'algorithm', company } }
    : { request: { posting: 'Rust engineer', paths, kinds: ['cover_letter'], generator: 'algorithm', company } };
  const letter = screen.getByRole('button', { name: origin === 'saved' ? 'Generate cover letter' : 'Generate tailored cover letter' }) as HTMLButtonElement;
  await clickGenerate(origin === 'saved' ? 'Generate cover letter' : 'Generate tailored cover letter');
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request(
    { name: 'Contoso Health', role: 'Data Engineer', focus: 'builds clinic software', source: 'website', sourceUrl: contosoSite.sourceUrl })));
  await waitFor(() => expect(letter.disabled).toBe(false));
  // Once the user rewords the phrase it is theirs, and no address is sent with it.
  fireEvent.change(field('What the company does'), { target: { value: 'builds software for clinics' } });
  fireEvent.click(letter);
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(command, request(
    { name: 'Contoso Health', role: 'Data Engineer', focus: 'builds software for clinics', source: 'user' })));
  expect(lookups()).toHaveLength(1);
});

test('a website result never overwrites a typed company or an edited phrase', async () => {
  mockWebsite(contoso, async () => contosoSite);
  render(<AuthoringDesk saved />);
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  fireEvent.change(field('What the company does'), { target: { value: 'runs data platforms for shops' } });
  fireEvent.change(field('Company website'), { target: { value: ' https://www.contoso-health.com/ ' } });
  fireEvent.click(fetchButton('www.contoso-health.com'));
  await screen.findByText('From www.contoso-health.com:');
  expect(lookups()).toEqual([['fetch_company_description', { url: 'https://www.contoso-health.com/' }]]);
  expect(field('Company').value).toBe('Contoso');
  expect(field('What the company does').value).toBe('runs data platforms for shops');
  await clickGenerate('Generate cover letter');
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cover_letter'], replaceExisting: false,
    generator: 'algorithm', company: { name: 'Contoso', role: 'Data Engineer', focus: 'runs data platforms for shops', source: 'user' } } }));
});

test('a phrase filled from the posting but not edited takes the website phrase', async () => {
  mockWebsite(contoso, async () => ({ ...contosoSite, name: null }));
  render(<AuthoringDesk saved />);
  await waitFor(() => expect(field('What the company does').value).toBe('builds analytics for retailers'));
  fireEvent.change(field('Company website'), { target: { value: 'contoso-health.com' } });
  fireEvent.click(fetchButton('contoso-health.com'));
  await waitFor(() => expect(field('What the company does').value).toBe('builds clinic software'));
  expect(field('Company').value).toBe('Contoso');
});

test('each website failure shows its fixed message and leaves the company details editable', async () => {
  let failure: unknown;
  mockWebsite(contoso, async () => { throw failure; });
  render(<AuthoringDesk saved />);
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  fireEvent.change(field('Role'), { target: { value: 'Platform Lead' } });
  fireEvent.change(field('Company website'), { target: { value: 'https://192.168.1.1' } });
  for (const [error, message] of [
    [{ code: 'company_url_invalid', message: 'SECRET' }, 'Enter a public https address such as https://example.com.'],
    [{ code: 'company_url_refused', message: 'SECRET' }, 'jobFinder only fetches public websites over HTTPS. Type the company description instead.'],
    [{ code: 'company_site_unreachable', message: 'SECRET' }, 'The company website could not be reached. Type the company description instead.'],
    [{ code: 'company_site_unavailable', message: 'SECRET' }, 'The company website did not return a page jobFinder can read. Type the company description instead.'],
    [{ code: 'company_site_empty', message: 'SECRET' }, 'The page did not contain a company description. Type one instead.'],
    [{ code: 'conflict', message: 'SECRET' }, 'Other work is running. Wait for it to finish, then look up the website again.'],
    [new Error('SECRET'), 'The company website could not be reached. Type the company description instead.'],
  ] as const) {
    failure = error;
    fireEvent.click(fetchButton('192.168.1.1'));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe(message));
    await waitFor(() => expect(fetchButton('192.168.1.1').disabled).toBe(false));
    expect(document.body.textContent).not.toContain('SECRET');
    expect(field('Company').value).toBe('Contoso');
    expect(field('Role').value).toBe('Platform Lead');
    expect(field('What the company does').value).toBe('builds analytics for retailers');
    expect(field('What the company does').disabled).toBe(false);
    expect(screen.queryByText(/^From 192/)).toBeNull();
  }
  expect(lookups()).toHaveLength(7);
});

test('a running website lookup keeps the panel busy and can be cancelled', async () => {
  let reject!: (error: unknown) => void;
  mockWebsite(contoso, () => new Promise((_, failed) => { reject = failed; }));
  render(<AuthoringDesk saved />);
  await waitFor(() => expect(field('Company').value).toBe('Contoso'));
  await screen.findByText('Detected from the posting.');
  fireEvent.change(field('Company website'), { target: { value: 'contoso.com' } });
  fireEvent.click(fetchButton('contoso.com'));
  expect((await screen.findByRole('status')).textContent).toBe('Requesting the public page at contoso.com...');
  expect(field('Company').disabled).toBe(true);
  expect(field('Company website').disabled).toBe(true);
  expect(fetchButton('contoso.com').disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.queryByRole('button', { name: 'Cancel generation' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Cancel website lookup' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('cancel_active_evaluation'));
  await act(async () => reject({ code: 'cancelled', message: 'The website lookup was cancelled.' }));
  expect((await screen.findByRole('alert')).textContent).toBe('The website lookup was cancelled.');
  expect(field('Company').disabled).toBe(false);
  expect(field('Company').value).toBe('Contoso');
  expect(screen.queryByRole('button', { name: 'Cancel website lookup' })).toBeNull();
});
