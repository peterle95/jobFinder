import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import App, { type Config, type Diagnostic } from './App';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(), Channel: vi.fn().mockImplementation(() => ({})) }));
const defaultOpenCodeExecutable = 'C:\\Users\\molze\\AppData\\Roaming\\npm\\node_modules\\opencode-ai\\bin\\opencode.exe';
const config: Config = { repository: 'C:\\disposable\\sources', workingDirectory: 'C:\\disposable\\working', opencodeExecutable: 'C:\\disposable\\opencode.exe', careerMaterialPaths: ['C:\\disposable\\cv.md'], dbHost: '127.0.0.1', dbPort: 5432, dbName: 'disposable', dbUser: 'test_user', passwordEnv: '' };
const missing: Diagnostic = { id: 'configuration', status: 'missing', message: 'Save local settings to begin.' };
const checks: Diagnostic[] = [missing,
  { id: 'opencode', status: 'missing', message: 'Install OpenCode. Adapter compatibility is deferred to #11.' },
  { id: 'postgres', status: 'unavailable', message: 'Start the local PostgreSQL service.' },
  { id: 'migrations', status: 'missing', message: 'Save valid local settings before verifying Evaluation storage; migrations apply automatically.' },
];
let persisted: Config | null;

beforeEach(() => {
  persisted = null;
  vi.mocked(isTauri).mockReturnValue(true);
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, diagnostic: missing, defaultOpencodeExecutable: defaultOpenCodeExecutable };
    if (command === 'run_diagnostics') return checks;
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'snapshot_sources') return [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }];
    throw new Error('Unexpected command');
  });
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

test('opens setup on its own page and returns to the Evaluation page', async () => {
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  expect(screen.getByRole('heading', { name: 'Local workspace' })).toBeTruthy();
  await waitFor(() => expect((screen.getByLabelText('OpenCode executable') as HTMLInputElement).value).toBe(defaultOpenCodeExecutable));
  expect(screen.queryByRole('heading', { name: 'Evaluate one posting' })).toBeNull();
  expect(await screen.findByText(/migrations apply automatically/)).toBeTruthy();
  expect(screen.getByText('Install OpenCode. Adapter compatibility is deferred to #11.')).toBeTruthy();
  expect(screen.getByText('Start the local PostgreSQL service.')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Back to jobFinder' }));
  expect(screen.getByRole('heading', { name: 'Evaluate one posting' })).toBeTruthy();
});

test('saves nonsecret form values, checks, and reloads the saved configuration after remount', async () => {
  const view = render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  await screen.findByText(/migrations apply automatically/);
  fireEvent.change(screen.getByLabelText('Obsidian repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  fireEvent.change(screen.getByLabelText('OpenCode executable'), { target: { value: config.opencodeExecutable } });
  fireEvent.change(screen.getByLabelText('Career-material files'), { target: { value: config.careerMaterialPaths[0] } });
  fireEvent.change(screen.getByLabelText('Database'), { target: { value: config.dbName } });
  fireEvent.change(screen.getByLabelText('User'), { target: { value: config.dbUser } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_config', { config });
  view.unmount();
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'list_evaluations') return [];
    return checks;
  });
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  await waitFor(() => expect((screen.getByLabelText('Obsidian repository') as HTMLInputElement).value).toBe(config.repository));
  await screen.findByText(/migrations apply automatically/);
  fireEvent.click(screen.getByRole('button', { name: 'Check saved settings' }));
  await screen.findByText('Checks complete. Results apply to saved settings, not unsaved edits.');
});

test('reviews the saved source boundary in Settings before creating snapshots through the desktop command', async () => {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'snapshot_sources') return [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }];
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  expect(await screen.findByRole('heading', { name: 'Saved source boundary' })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Saved settings checks' })).toBeTruthy();
  expect(screen.getAllByText(config.careerMaterialPaths[0])).toHaveLength(2);
  expect(invoke).not.toHaveBeenCalledWith('snapshot_sources', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Check selected sources' }));
  expect(await screen.findByText('cv.md - 2 bytes')).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('snapshot_sources', { paths: config.careerMaterialPaths });
});

test('keeps invalid edits visible and never renders raw bridge errors', async () => {
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  await screen.findByText(/migrations apply automatically/);
  fireEvent.change(screen.getByLabelText('Obsidian repository'), { target: { value: 'relative' } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  vi.mocked(invoke).mockResolvedValueOnce({ id: 'configuration', status: 'invalid', message: 'Choose absolute directories.' });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await waitFor(() => expect(screen.getAllByText('Choose absolute directories.')).toHaveLength(2));
  expect((screen.getByLabelText('Obsidian repository') as HTMLInputElement).value).toBe('relative');
  vi.mocked(invoke).mockRejectedValueOnce(new Error('postgres://user:SECRET@remote/db'));
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText(/Settings could not be saved/);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('browser preview is explicitly disconnected, with no backend calls or pretend persistence', async () => {
  vi.mocked(isTauri).mockReturnValue(false);
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  expect(await screen.findByText(/Browser preview only/)).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Save & check setup' }) as HTMLButtonElement).disabled).toBe(true);
  expect(invoke).not.toHaveBeenCalled();
});

test('shows the recommendation details and document choices after an Evaluation finishes', async () => {
  const report = {
    score: 100, recommendation: 'Strong match',
    criteria: [{ title: 'Relevant experience', weight: 100, status: 'meets', rationale: 'The frozen source supports the requirement.',
      evidence: [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt: 'Frozen excerpt.', url: null }] }],
    strengths: ['Relevant experience'], gaps: [], uncertainty: [], conflicts: [], actions: ['Confirm scope in interview'], sources: [],
  };
  const evaluation = { id: '1', posting: 'Senior engineer posting', lifecycle: 'accepted', acceptedReport: report, acceptedRunId: '1', createdAt: 'now',
    snapshots: [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }],
    runs: [{ id: '1', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'fake-model', effort: 'low', durationMs: 1 }], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return evaluation;
    if (command === 'retry_evaluation') return { ...evaluation, runs: [...evaluation.runs, { id: '2', priorRunId: '1', purpose: 'evaluation', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'fake-model', effort: 'low', durationMs: 1, diagnostics: [] }] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  expect(await screen.findByRole('heading', { name: 'Evaluate one posting' })).toBeTruthy();
  const start = screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement;
  expect(start.disabled).toBe(true);
  fireEvent.change(screen.getByPlaceholderText('Paste the job posting text here'), { target: { value: 'Senior engineer posting' } });
  expect(start.disabled).toBe(false);
  fireEvent.click(start);
  expect(await screen.findByRole('heading', { name: 'Strong match' })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Proposed documents' })).toBeTruthy();
  expect(screen.getByText('Relevant experience - 100%')).toBeTruthy();
  expect(screen.getByText(/frozen source supports/)).toBeTruthy();
  expect(screen.getByText('Frozen excerpt.')).toBeTruthy();
  expect(screen.getByText('Relevant experience')).toBeTruthy();
  expect(screen.getByText('Confirm scope in interview')).toBeTruthy();
  expect(screen.queryByLabelText('Selected Evaluation')).toBeNull();
  expect(screen.queryByLabelText('Evaluation source snapshots')).toBeNull();
  expect(screen.queryByLabelText('Run history')).toBeNull();
  expect(screen.queryByPlaceholderText('Paste the job posting text here')).toBeNull();
    expect(invoke).toHaveBeenCalledWith('start_evaluation', {
      posting: 'Senior engineer posting', paths: config.careerMaterialPaths, promptVersion: 'evaluation.v2', model: null, variant: null, timeoutMs: null, onEvent: {},
    });
    fireEvent.click(screen.getByRole('button', { name: 'Evaluate another job posting' }));
    expect(screen.getByRole('heading', { name: 'Evaluate one posting' })).toBeTruthy();
    expect((screen.getByPlaceholderText('Paste the job posting text here') as HTMLTextAreaElement).value).toBe('');
  });

test('sends the inline-context prompt version when selected', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return { id: '1', posting: 'Posting', lifecycle: 'failed', acceptedReport: null, acceptedRunId: null, createdAt: 'now', snapshots: [], runs: [], documents: [] };
    if (command === 'list_evaluations') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', { name: 'Evaluate one posting' });
  fireEvent.change(screen.getByPlaceholderText('Paste the job posting text here'), { target: { value: 'Posting' } });
  fireEvent.change(screen.getByLabelText('Evaluation prompt'), { target: { value: 'evaluation.v2' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('start_evaluation', expect.objectContaining({ promptVersion: 'evaluation.v2' })));
});

test('sends selected model, effort variant, and positive timeout', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return { id: '1', posting: 'Posting', lifecycle: 'failed', acceptedReport: null, acceptedRunId: null, createdAt: 'now', snapshots: [], runs: [], documents: [] };
    if (command === 'list_evaluations') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', { name: 'Evaluate one posting' });
  fireEvent.change(screen.getByPlaceholderText('Paste the job posting text here'), { target: { value: 'Posting' } });
  fireEvent.change(screen.getByLabelText('Model (optional)'), { target: { value: 'provider/fast' } });
  fireEvent.change(screen.getByLabelText('Effort variant (optional)'), { target: { value: 'minimal' } });
  fireEvent.change(screen.getByLabelText('Timeout (seconds, optional)'), { target: { value: '30' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('start_evaluation', expect.objectContaining({ model: 'provider/fast', variant: 'minimal', timeoutMs: 30000 })));
});

test('keeps a failed Evaluation visible without rendering raw bridge errors', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') throw new Error('postgres://user:SECRET@remote/db');
    throw new Error('Unexpected command');
  });
  render(<App />);
  expect(await screen.findByRole('heading', { name: 'Evaluate one posting' })).toBeTruthy();
  fireEvent.change(screen.getByPlaceholderText('Paste the job posting text here'), { target: { value: 'Posting' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText(/could not complete/);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('previews a Quality Review without confirming it until explicit confirmation', async () => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const evaluation = {
    id: '1', posting: 'Senior engineer posting', lifecycle: 'accepted', acceptedReport: report, acceptedRunId: '1', createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '1', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'fake-model', effort: 'low', durationMs: 1 }],
  };
  const preview = { previewId: 'quality-review-1', recordPath: 'C:\\disposable\\sources\\docs\\quality-reviews\\review-e1.md', indexPath: 'C:\\disposable\\sources\\docs\\quality-reviews\\index.md' };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_evaluations') return [];
    if (command === 'start_evaluation') return evaluation;
    if (command === 'preview_quality_review') return preview;
    if (command === 'confirm_quality_review') return { ...preview, indexUpdated: true };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', { name: 'Evaluate one posting' });
  fireEvent.change(screen.getByPlaceholderText('Paste the job posting text here'), { target: { value: evaluation.posting } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByRole('button', { name: 'Review Evaluation' });
  fireEvent.click(screen.getByRole('button', { name: 'Review Evaluation' }));
  fireEvent.change(screen.getByLabelText('Factuality score (1-5)'), { target: { value: '5' } });
  fireEvent.change(screen.getByLabelText('Evidence support score (1-5)'), { target: { value: '5' } });
  fireEvent.change(screen.getByLabelText('Job relevance score (1-5)'), { target: { value: '5' } });
  fireEvent.change(screen.getByLabelText('Usability score (1-5)'), { target: { value: '5' } });
  fireEvent.change(screen.getByLabelText('Verdict'), { target: { value: 'Accurate and useful' } });
  fireEvent.click(screen.getByRole('button', { name: 'Preview Quality Review' }));
  expect(await screen.findByText('Preview only. No files have been written.')).toBeTruthy();
  expect(screen.getByText(preview.recordPath)).toBeTruthy();
  expect(screen.getByText(preview.indexPath)).toBeTruthy();
  expect(screen.getByText(/Sensitive-data warning/)).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('preview_quality_review', {
    request: {
      evaluationId: '1', target: { kind: 'evaluation' }, factuality: 5, evidenceSupport: 5,
      jobRelevance: 5, usability: 5, verdict: 'Accurate and useful',
    },
  });
  expect(invoke).not.toHaveBeenCalledWith('confirm_quality_review', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Confirm Quality Review' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('confirm_quality_review', { previewId: preview.previewId }));
});

test('exposes cancellation while an Evaluation Run is active', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return new Promise(() => {});
    if (command === 'cancel_active_evaluation') return undefined;
    throw new Error('Unexpected command');
  });
  render(<App />);
  expect(await screen.findByRole('heading', { name: 'Evaluate one posting' })).toBeTruthy();
  fireEvent.change(screen.getByPlaceholderText('Paste the job posting text here'), { target: { value: 'Posting' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Cancel active Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('cancel_active_evaluation'));
  expect(screen.getByText('Cancelling the active Run...')).toBeTruthy();
});

test('does not report a failed save when only the subsequent checks fail', async () => {
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  await screen.findByText(/migrations apply automatically/);
  fireEvent.change(screen.getByLabelText('Obsidian repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  vi.mocked(invoke).mockResolvedValueOnce({ id: 'configuration', status: 'ready', message: 'Settings saved.' })
    .mockRejectedValueOnce(new Error('SECRET'))
    .mockResolvedValueOnce({ config, diagnostic: { ...missing, status: 'ready' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings were saved, but diagnostics could not complete. Use Check saved settings to try again.');
  expect(document.body.textContent).not.toContain('SECRET');
});

test('shows lifecycle-labelled history and loads only the selected Evaluation', async () => {
  const accepted = { id: '1', title: 'Accepted posting', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', score: 92, recommendation: 'Strong match' };
  const incomplete = { id: '2', title: 'Incomplete posting', lifecycle: 'incomplete', createdAt: '2026-09-08T12:00:00Z', score: null, recommendation: null };
  const cancelled = { id: '3', title: 'Cancelled posting', lifecycle: 'cancelled', createdAt: '2026-09-07T12:00:00Z', score: null, recommendation: null };
  const failed = { id: '4', title: 'Failed posting', lifecycle: 'failed', createdAt: '2026-09-06T12:00:00Z', score: null, recommendation: null };
  const active = { id: '5', title: 'Active posting', lifecycle: 'submitted', createdAt: '2026-09-05T12:00:00Z', score: null, recommendation: null };
  const acceptedReport = { score: 92, recommendation: 'Strong match', criteria: [{ title: 'Evidence', weight: 100, status: 'meets', rationale: 'Accepted evidence.', evidence: [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt: 'Accepted excerpt.', url: null }] }], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const acceptedLoaded = { ...accepted, posting: 'Accepted posting', acceptedReport, acceptedRunId: '1', snapshots: [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }], runs: [{ id: '1', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'accepted-model', effort: 'low', durationMs: 1 }], documents: [] };
  const loaded = { ...incomplete, posting: 'Incomplete posting', acceptedReport: null, acceptedRunId: null, snapshots: [], runs: [{ id: '2', priorRunId: null, purpose: 'evaluation', lifecycle: 'incomplete', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'fake-model', effort: 'low', durationMs: 1 }], documents: [] };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_evaluations') return [accepted, incomplete, cancelled, failed, active];
    if (command === 'load_evaluation') return (args as { evaluationId: string }).evaluationId === '1' ? acceptedLoaded : loaded;
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Evaluation history' }));
  expect(await screen.findByRole('heading', { name: 'Evaluation history' })).toBeTruthy();
  for (const lifecycle of ['accepted', 'incomplete', 'cancelled', 'failed', 'submitted']) {
    expect(screen.getByText(lifecycle, { exact: true })).toBeTruthy();
  }
  fireEvent.click(screen.getByRole('button', { name: /accepted posting/i }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('load_evaluation', { evaluationId: '1' }));
  expect(screen.getByLabelText('Generated documents')).toBeTruthy();
  expect(screen.getByText('Accepted excerpt.')).toBeTruthy();
  expect(screen.queryByLabelText('Selected Evaluation')).toBeNull();
  expect(screen.queryByLabelText('Evaluation source snapshots')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Evaluation history' }));
  fireEvent.click(screen.getByRole('button', { name: /incomplete posting/i }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('load_evaluation', { evaluationId: '2' }));
  expect(screen.getByRole('heading', { name: 'Evaluate one posting' })).toBeTruthy();
  expect(screen.queryByLabelText('Accepted report')).toBeNull();
  expect(screen.queryByText('Accepted excerpt.')).toBeNull();
  expect(screen.getByLabelText('Selected Evaluation').textContent).toContain('Incomplete posting');
  expect(screen.getByLabelText('Run history').textContent).toContain('fake-model');
});

test('loads, edits, replaces, and copies Generated Documents only for the selected Evaluation', async () => {
  const acceptedReport = { score: 92, recommendation: 'Strong match', criteria: [{ title: 'Evidence', weight: 100, status: 'meets', rationale: 'Accepted evidence.', evidence: [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt: 'Accepted excerpt.', url: null }] }], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const first = { id: '1', title: 'First posting', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', score: 92, recommendation: 'Strong match' };
  const second = { id: '2', title: 'Second posting', lifecycle: 'accepted', createdAt: '2026-09-08T12:00:00Z', score: 92, recommendation: 'Strong match' };
  const firstDocument = { id: '11', kind: 'cv', generatedContent: '# Generated CV', content: '# Edited CV', updatedAt: 'now', generationRunId: null };
  const secondDocument = { id: '22', kind: 'cover_letter', generatedContent: '# Generated letter', content: '# Generated letter', updatedAt: 'now', generationRunId: null };
  const run = { id: '1', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'fake-model', effort: 'low', durationMs: 1 };
  const loaded = (item: typeof first, documents: typeof firstDocument[]) => ({ ...item, posting: item.title, acceptedReport, acceptedRunId: '1', snapshots: [], runs: [run], documents });
  let rejectFirstGeneration: (error: Error) => void = () => {};
  const clipboard = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_evaluations') return [first, second];
    if (command === 'load_evaluation') return (args as { evaluationId: string }).evaluationId === '1'
      ? loaded(first, [firstDocument]) : loaded(second, [secondDocument]);
    if (command === 'save_generated_document') return { ...firstDocument, content: (args as { content: string }).content };
    if (command === 'generate_documents') {
      const request = (args as { request: { evaluationId: string; kinds: string[]; replaceExisting: boolean } }).request;
      if (request.evaluationId === first.id && request.kinds.includes('cover_letter') && !request.replaceExisting) {
        return new Promise<Array<typeof firstDocument>>((_, reject) => { rejectFirstGeneration = reject; });
      }
      if (!request.replaceExisting) throw new Error('protected');
      return [{ ...firstDocument, generatedContent: '# Replacement CV', content: '# Replacement CV' }];
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.click(screen.getByRole('button', { name: 'Evaluation history' }));
  await screen.findByRole('heading', { name: 'Evaluation history' });
  fireEvent.click(screen.getByRole('button', { name: /first posting/i }));
  expect(await screen.findByDisplayValue('# Edited CV')).toBeTruthy();
  expect(screen.queryByDisplayValue('# Generated letter')).toBeNull();
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Local edit' } });
  expect(screen.getByText('Editing unsaved changes.')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('save_generated_document', { evaluationId: '1', documentId: '11', content: '# Local edit' }));
  fireEvent.click(screen.getByRole('button', { name: 'Copy CV' }));
  await waitFor(() => expect(clipboard).toHaveBeenCalledWith('# Local edit'));
  expect(screen.getByText('CV copied.')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Generate CV' }));
  await screen.findByText(/Existing generated content is protected/);
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '1', kinds: ['cv'], replaceExisting: false } });
  fireEvent.click(screen.getByRole('button', { name: 'Replace CV' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '1', kinds: ['cv'], replaceExisting: true } }));
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  fireEvent.click(screen.getByRole('button', { name: 'Evaluation history' }));
  await waitFor(() => expect((screen.getByRole('button', { name: /second posting/i }) as HTMLButtonElement).disabled).toBe(true));
  fireEvent.click(screen.getByRole('button', { name: 'Open settings' }));
  expect((screen.getByRole('button', { name: 'Save & check setup' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.queryByRole('button', { name: 'Start Evaluation' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Retry latest Run' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Back to jobFinder' }));
  rejectFirstGeneration(new Error('protected'));
  await screen.findByRole('button', { name: 'Replace cover letter' });
  fireEvent.click(screen.getByRole('button', { name: 'Evaluation history' }));
  fireEvent.click(screen.getByRole('button', { name: /second posting/i }));
  expect(await screen.findByDisplayValue('# Generated letter')).toBeTruthy();
  expect(screen.queryByDisplayValue('# Replacement CV')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Replace cover letter' })).toBeNull();
});
