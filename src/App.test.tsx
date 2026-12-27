import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { Channel, isTauri } from '@tauri-apps/api/core';
import { emit, listen } from '@tauri-apps/api/event';
import App, { OPEN_EVALUATION_EVENT, type Config, type Diagnostic, type Report, type Run } from './App';
import type { GeneratedDocument } from './DocumentAuthoring';

const invoke = vi.hoisted(() => vi.fn<typeof import('@tauri-apps/api/core').invoke>());
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: Parameters<typeof invoke>) => args[0] === 'opencode_models'
    ? Promise.resolve({ models: [{ id: 'test/demo', name: 'Demo', efforts: [] }], current: null }) : args[0] === 'document_language_options'
    ? Promise.resolve({ detected: 'english', selected: 'english', english: null, german: null })
    : invoke(...args),
  isTauri: vi.fn(),
  Channel: vi.fn().mockImplementation(() => ({})),
}));
vi.mock('@tauri-apps/api/event', () => ({ emit: vi.fn(), listen: vi.fn() }));
const config: Config = { schemaVersion: 2, repository: 'C:\\disposable\\sources', workingDirectory: 'C:\\disposable\\working', careerMaterialPaths: ['C:\\disposable\\cv.md'], dbHost: '127.0.0.1', dbPort: 5432, dbName: 'disposable', dbUser: 'test_user', decisionProvider: 'clef-flash', decisionEndpoint: 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-flash' };
const jevConfig: Config = { ...config, decisionProvider: 'jev', decisionEndpoint: 'https://api.typesafe.ai/v1/systemone' };
const startHeading = { name: 'New application' };
const directGenerate = 'Generate';
const missing: Diagnostic = { id: 'configuration', status: 'missing', message: 'Save local settings to begin.' };
const checks: Diagnostic[] = [missing,
  { id: 'opencode', status: 'missing', message: 'Install OpenCode for documents only.' },
  { id: 'jev', status: 'ready', message: 'Jev authenticated successfully.' },
  { id: 'postgres', status: 'unavailable', message: 'Start the local PostgreSQL service.' },
  { id: 'migrations', status: 'missing', message: 'Save valid local settings before verifying Evaluation storage; migrations apply automatically.' },
];
let persisted: Config | null;

Object.assign(HTMLDialogElement.prototype, {
  showModal(this: HTMLDialogElement) { this.open = true; },
  close(this: HTMLDialogElement) { this.open = false; },
});

beforeEach(() => {
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {});
  persisted = null;
  vi.mocked(isTauri).mockReturnValue(true);
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'snapshot_sources') return [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }];
    throw new Error('Unexpected command');
  });
});
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); vi.resetAllMocks(); window.location.hash = ''; });

async function clickGenerate(name: string | RegExp) {
  const button = await screen.findByRole<HTMLButtonElement>('button', { name });
  await waitFor(() => expect(button.disabled).toBe(false));
  fireEvent.click(button);
}

function showDocuments() {
  fireEvent.click(screen.getByRole('tab', { name: 'Documents' }));
}

function chooseOutput(value: 'cv' | 'cover_letter' | 'both') {
  fireEvent.change(screen.getByRole('combobox', { name: 'Output' }), { target: { value } });
}

async function openTailoredDraft(kind: GeneratedDocument['kind']) {
  const label = kind === 'cv' ? 'CV' : 'cover letter';
  const button = await screen.findByRole('button', { name: `Open ${label}` });
  const dialog = button.closest('section')!.querySelector<HTMLDialogElement>('dialog.split-document-editor')!;
  dialog.showModal = () => { dialog.open = true; };
  dialog.close = () => { dialog.open = false; dialog.dispatchEvent(new Event('close')); };
  fireEvent.click(button);
  return within(screen.getByRole('dialog', { name: `Edit ${label}` })).getByRole<HTMLTextAreaElement>('textbox', { name: `Tailored ${label}` });
}

function closeTailoredDraft() {
  fireEvent.click(screen.getByRole('button', { name: 'Close editor' }));
}

async function openSettingsDialog(name: string | RegExp, title = name) {
  fireEvent.click(await screen.findByRole('button', { name }));
  return screen.findByRole('dialog', { name: title });
}

function closeSettingsDialog(name = 'Close dialog') {
  fireEvent.click(screen.getByRole('button', { name }));
}

const setupTitle = 'Set up jobFinder';
const checksButton = /^Setup (checks|ready|needs attention)/;
const checksTitle = 'Setup checks';
const decisionCard = /^Decision engine /;
const careerCard = /^Career materials /;
const qualificationCard = /^Qualifications /;

async function openEvaluationInMain(evaluationId: string) {
  const call = await waitFor(() => {
    const found = vi.mocked(listen).mock.calls.find(([event]) => event === OPEN_EVALUATION_EVENT);
    expect(found).toBeTruthy();
    return found as unknown as [string, (event: { payload: { evaluation_id: string } }) => void];
  });
  call[1]({ payload: { evaluation_id: evaluationId } });
}

async function openEvidence(title: string) {
  const back = screen.queryByRole('link', { name: '← All requirements' });
  if (back) fireEvent.click(back);
  const overview = await screen.findByRole('main', { name: 'Accepted report' });
  const breakdown = within(overview).queryByRole('link', { name: /Requirements & why they match/ });
  if (breakdown) fireEvent.click(breakdown);
  const row = (await screen.findByText(title, { selector: '.title' })).closest('details')!;
  if (!row.open) fireEvent.click(row.querySelector('summary')!);
  fireEvent.click(within(row).getByRole('link', { name: /Review .*evidence/ }));
  return (await screen.findByRole('heading', { name: title })).closest('section')!;
}

test('Settings shows the legacy first file as English and saves both Primary CV selections', async () => {
  window.location.hash = '#/settings';
  const other = 'C:\\disposable\\portfolio.pdf';
  const german = 'C:\\disposable\\lebenslauf.md';
  persisted = { ...config, careerMaterialPaths: [...config.careerMaterialPaths, other] };
  render(<App />);
  await openSettingsDialog(careerCard, 'Career materials');
  const english = await screen.findByLabelText<HTMLInputElement>('English CV');
  await waitFor(() => expect(english.value).toBe(config.careerMaterialPaths[0]));
  expect(screen.getByLabelText<HTMLTextAreaElement>('Other files').value).toBe(other);
  fireEvent.change(screen.getByLabelText('German CV'), { target: { value: german } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('save_config', {
    config: expect.objectContaining({ englishPrimaryCvPath: config.careerMaterialPaths[0], germanPrimaryCvPath: german, careerMaterialPaths: [other] }),
  }));
});

test('Settings saves Prepared Paragraphs separately from career materials', async () => {
  window.location.hash = '#/settings';
  persisted = config;
  render(<App />);
  await openSettingsDialog(careerCard, 'Career materials');
  const input = await screen.findByLabelText<HTMLInputElement>('Prepared paragraphs');
  const english = screen.getByLabelText<HTMLInputElement>('English CV');
  await waitFor(() => expect(english.value).toBe(config.careerMaterialPaths[0]));
  const paragraphs = `${config.repository}\\paragraphs.md`;
  fireEvent.change(input, { target: { value: ` ${paragraphs} ` } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('save_config', {
    config: expect.objectContaining({ preparedParagraphsPath: paragraphs, careerMaterialPaths: [] }),
  }));
});

test('uses backend defaults and sends secrets only through dedicated setup commands', async () => {
  window.location.hash = '#/settings';
  let provisioned = false;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, defaults: { ...config, repository: '', careerMaterialPaths: [] }, diagnostic: missing };
    if (command === 'save_decision_key') return { id: 'clef-flash', status: 'ready', message: 'Key saved.' };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'run_diagnostics') return checks.map(check => check.id === 'postgres' && provisioned ? { ...check, status: 'ready' } : check);
    if (command === 'provision_database') { provisioned = true; return { id: 'migrations', status: 'ready', message: 'Database ready.' }; }
    if (command === 'list_evaluations') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(setupTitle);
  fireEvent.change(screen.getByLabelText('General information repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('English Primary CV'), { target: { value: config.careerMaterialPaths[0] } });
  fireEvent.change(screen.getByLabelText('Decision-engine key'), { target: { value: 'JEV-SECRET' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings saved.');
  await openSettingsDialog(/^Local storage /, 'Local storage');
  await screen.findByText('One-time PostgreSQL setup');
  expect(invoke).toHaveBeenCalledWith('save_decision_key', { provider: 'clef-flash', key: 'JEV-SECRET' });
  expect(invoke).toHaveBeenCalledWith('save_config', { config: { ...config, careerMaterialPaths: [], englishPrimaryCvPath: config.careerMaterialPaths[0] } });
  expect(screen.queryByLabelText('Decision-engine key')).toBeNull();
  fireEvent.change(screen.getByLabelText('Administrator password'), { target: { value: 'ADMIN-SECRET' } });
  fireEvent.click(screen.getByRole('button', { name: 'Create local database' }));
  await screen.findByText('Database ready.');
  expect(invoke).toHaveBeenCalledWith('provision_database', { user: 'postgres', password: 'ADMIN-SECRET' });
  await waitFor(() => expect(screen.queryByLabelText('Administrator password')).toBeNull());
  expect(JSON.stringify(persisted)).not.toContain('SECRET');
  expect(document.body.textContent).not.toContain('SECRET');
});

test('rejects a whitespace-only repository before writing a first-run credential', async () => {
  window.location.hash = '#/settings';
  render(<App />);
  const setup = within(await openSettingsDialog(setupTitle));
  const repository = setup.getByLabelText<HTMLInputElement>('General information repository');
  fireEvent.change(repository, { target: { value: ' \t\u00a0 ' } });
  fireEvent.change(setup.getByLabelText('Decision-engine key'), { target: { value: 'UNSAVED-SECRET' } });

  expect(repository.validity.patternMismatch).toBe(true);
  fireEvent.click(setup.getByRole('button', { name: 'Save & check setup' }));
  fireEvent.submit(repository.form!);

  expect(setup.getByRole('status').textContent).toBe('Enter a repository folder path.');
  expect(invoke).not.toHaveBeenCalledWith('save_decision_key', expect.anything());
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
});

test('new users start on Gemini and can explicitly configure the free-tier Provider', async () => {
  window.location.hash = '#/settings';
  const clefEndpoint = 'https://api.cloudflare.com/client/v4/accounts/test-account/ai/run/@cf/cloudflare/clef-flash';
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    // Omit backend defaults to exercise the frontend first-run fallback too.
    if (command === 'load_config') return { config: persisted, diagnostic: missing };
    if (command === 'save_decision_key') return { id: 'clef-flash', status: 'ready', message: 'Decision-engine key saved in the OS credential manager.' };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'run_diagnostics') return checks;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(setupTitle);
  let provider = screen.getByLabelText('Decision-engine provider') as HTMLSelectElement;
  expect(provider.value).toBe('gemini');
  expect((screen.getByLabelText('Decision-engine endpoint') as HTMLInputElement).value).toBe('https://generativelanguage.googleapis.com/v1beta/decisions');
  fireEvent.change(provider, { target: { value: 'clef-flash' } });
  expect(provider.value).toBe('clef-flash');
  expect((screen.getByLabelText('Decision-engine endpoint') as HTMLInputElement).value).toContain('ACCOUNT_ID');
  expect(screen.getByText(/Replace ACCOUNT_ID/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Decision-engine endpoint'), { target: { value: clefEndpoint } });
  expect(screen.getByText(/Free-tier hosted: selected career text/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('General information repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('English Primary CV'), { target: { value: config.careerMaterialPaths[0] } });
  fireEvent.change(screen.getByLabelText('Decision-engine key'), { target: { value: 'CLEF-SECRET' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_decision_key', { provider: 'clef-flash', key: 'CLEF-SECRET' });
  expect(invoke).toHaveBeenCalledWith('save_config', { config: expect.objectContaining({ decisionProvider: 'clef-flash', decisionEndpoint: clefEndpoint }) });
  await openSettingsDialog(decisionCard, 'Decision engine');
  provider = within(screen.getByRole('dialog')).getByLabelText('Evaluation provider') as HTMLSelectElement;
  expect((screen.getByLabelText('Decision-engine key') as HTMLInputElement).value).toBe('');
  expect(document.body.textContent).not.toContain('SECRET');
  fireEvent.change(provider, { target: { value: 'jev' } });
  expect(screen.getByText(/Jev hosted: selected career text/)).toBeTruthy();
  expect((screen.getByLabelText('Endpoint') as HTMLInputElement).value).toBe('https://api.typesafe.ai/v1/systemone');
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_config', { config: expect.objectContaining({ decisionProvider: 'jev', decisionEndpoint: 'https://api.typesafe.ai/v1/systemone' }) });
  await openSettingsDialog(decisionCard, 'Decision engine');
  provider = within(screen.getByRole('dialog')).getByLabelText('Evaluation provider') as HTMLSelectElement;
  fireEvent.change(provider, { target: { value: 'clef-omni' } });
  expect(provider.value).toBe('clef-omni');
  expect((screen.getByLabelText('Endpoint') as HTMLInputElement).value).toContain('clef-omni');
  expect(screen.getByText(/Free-tier hosted \(larger model\)/)).toBeTruthy();
});

test('community option shows stored-data warning; declining keeps current Provider with no side effects', async () => {
  window.location.hash = '#/settings';
  const layaEndpoint = 'https://api.laya.community/v1/systemone';
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, defaults: { ...config, repository: '', careerMaterialPaths: [] }, diagnostic: missing };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'run_diagnostics') return checks;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(setupTitle);
  const provider = screen.getByLabelText('Decision-engine provider') as HTMLSelectElement;
  const endpoint = screen.getByLabelText('Decision-engine endpoint') as HTMLInputElement;
  expect(provider.value).toBe('clef-flash');
  fireEvent.change(provider, { target: { value: 'laya' } });
  expect(await screen.findByText(/may be stored/i)).toBeTruthy();
  expect(provider.value).toBe('clef-flash');
  expect(endpoint.value).not.toBe(layaEndpoint);
  fireEvent.click(screen.getByRole('button', { name: /not now|decline/i }));
  await waitFor(() => expect(screen.queryByText(/may be stored/i)).toBeNull());
  expect(provider.value).toBe('clef-flash');
  expect(endpoint.value).not.toBe(layaEndpoint);
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  expect(invoke).not.toHaveBeenCalledWith('save_decision_key', expect.anything());
});

test('accepting the community warning selects laya and retains the warning on its Run', async () => {
  window.location.hash = '#/settings';
  const layaEndpoint = 'https://api.laya.community/v1/systemone';
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, defaults: { ...config, repository: '', careerMaterialPaths: [] }, diagnostic: missing };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'run_diagnostics') return checks;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(setupTitle);
  const provider = screen.getByLabelText('Decision-engine provider') as HTMLSelectElement;
  fireEvent.change(provider, { target: { value: 'laya' } });
  await screen.findByText(/may be stored/i);
  fireEvent.click(screen.getByRole('button', { name: /accept|use community/i }));
  await waitFor(() => expect(provider.value).toBe('laya'));
  expect((screen.getByLabelText('Decision-engine endpoint') as HTMLInputElement).value).toBe(layaEndpoint);
  expect(screen.getByText(/may be stored/i)).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
});

test('hosted switching binds a newly entered Jev secret to Jev and restores only its saved custom recipient', async () => {
  window.location.hash = '#/settings';
  persisted = { ...config, decisionProvider: 'jev', decisionEndpoint: 'https://jev.example/v1/systemone' };
  const baseInvoke = vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation(async (command, args) => command === 'save_decision_key'
    ? { id: 'jev', status: 'ready', message: 'Key saved.' } : baseInvoke(command, args));
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(decisionCard, 'Decision engine');
  const provider = within(screen.getByRole('dialog')).getByLabelText('Evaluation provider');
  fireEvent.click(screen.getByText('Connection settings'));
  const endpoint = screen.getByLabelText('Endpoint') as HTMLInputElement;
  fireEvent.change(provider, { target: { value: 'clef-flash' } });
  expect(endpoint.value).toBe(config.decisionEndpoint);
  fireEvent.change(endpoint, { target: { value: 'https://clef.example/v1/systemone' } });
  fireEvent.change(provider, { target: { value: 'jev' } });
  expect(endpoint.value).toBe('https://jev.example/v1/systemone');
  fireEvent.click(screen.getByRole('button', { name: 'Replace API key' }));
  fireEvent.change(screen.getByLabelText('Decision-engine key'), { target: { value: 'NEW-JEV-SECRET' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('save_decision_key', { provider: 'jev', key: 'NEW-JEV-SECRET' }));
  expect(invoke).toHaveBeenCalledWith('save_config', { config: expect.objectContaining({ decisionProvider: 'jev', decisionEndpoint: 'https://jev.example/v1/systemone' }) });
});

test('community acceptance persists its recipient and a changed endpoint needs new consent before save', async () => {
  window.location.hash = '#/settings';
  persisted = { ...config };
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(decisionCard, 'Decision engine');
  fireEvent.change(within(screen.getByRole('dialog')).getByLabelText('Evaluation provider'), { target: { value: 'laya' } });
  fireEvent.click(screen.getByRole('button', { name: 'Accept and use community' }));
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await screen.findByText('Settings saved.');
  expect(persisted).toEqual(expect.objectContaining({
    decisionProvider: 'laya', communityConsentEndpoint: 'https://api.laya.community/v1/systemone',
  }));
  await openSettingsDialog(decisionCard, 'Decision engine');
  vi.mocked(invoke).mockClear();
  const endpoint = screen.getByLabelText('Endpoint') as HTMLInputElement;
  fireEvent.change(endpoint, { target: { value: 'https://community.example/v1/systemone' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  const warning = await screen.findByRole('alertdialog', { name: 'Community endpoint warning' });
  expect(warning.textContent).toContain('https://community.example/v1/systemone');
  fireEvent.click(within(warning).getByRole('button', { name: 'Not now' }));
  expect(endpoint.value).toBe('https://community.example/v1/systemone');
  expect(persisted?.decisionEndpoint).toBe('https://api.laya.community/v1/systemone');
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  fireEvent.click(screen.getByRole('button', { name: 'Accept and use community' }));
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(persisted?.communityConsentEndpoint).toBe('https://community.example/v1/systemone'));
});

test('a relabeled community recipient cannot save or submit a key without acceptance', async () => {
  window.location.hash = '#/settings';
  persisted = { ...config, decisionProvider: 'jev' };
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(decisionCard, 'Decision engine');
  const endpoint = screen.getByLabelText('Endpoint') as HTMLInputElement;
  fireEvent.change(endpoint, { target: { value: 'https://API.LAYA.COMMUNITY.:443/v1/systemone' } });
  fireEvent.change(screen.getByLabelText('Decision-engine key'), { target: { value: 'UNSENT-SECRET' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  const warning = await screen.findByRole('alertdialog', { name: 'Community endpoint warning' });
  fireEvent.click(within(warning).getByRole('button', { name: 'Not now' }));
  expect(endpoint.value).toBe('https://API.LAYA.COMMUNITY.:443/v1/systemone');
  expect(within(screen.getByRole('dialog')).getByLabelText<HTMLSelectElement>('Evaluation provider').value).toBe('jev');
  expect((screen.getByLabelText('Decision-engine key') as HTMLInputElement).value).toBe('UNSENT-SECRET');
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  expect(invoke).not.toHaveBeenCalledWith('save_decision_key', expect.anything());
});

test('Cancel and Escape discard the decision draft and its credential without touching saved settings', async () => {
  window.location.hash = '#/settings';
  persisted = jevConfig;
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  for (const dismiss of ['button', 'escape']) {
    const dialog = await openSettingsDialog(decisionCard, 'Decision engine');
    const provider = within(dialog).getByLabelText<HTMLSelectElement>('Evaluation provider');
    const key = within(dialog).getByLabelText<HTMLInputElement>('Decision-engine key');
    expect(provider.value).toBe('jev');
    expect(key.value).toBe('');
    fireEvent.change(provider, { target: { value: 'clef-omni' } });
    fireEvent.change(key, { target: { value: 'UNSAVED-SECRET' } });
    if (dismiss === 'button') closeSettingsDialog('Cancel');
    else fireEvent(dialog, new Event('cancel', { cancelable: true }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByRole('button', { name: /Decision engine Jev/ })).toBeTruthy();
  }
  expect(persisted).toEqual(jevConfig);
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'save_config' || command === 'save_decision_key')).toEqual([]);
});

test('laya run exposes its raw response and stored-data warning under Technical details', async () => {
  const layaEndpoint = 'https://api.laya.community/v1/systemone';
  const raw = JSON.stringify({ model: 'laya-1', answers: {} });
  const evaluation = { id: '9', posting: 'Rust experience', lifecycle: 'completed', acceptedReport: null, createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '9', priorRunId: null, lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'laya-1',
      provider: 'laya', endpoint: layaEndpoint, effort: 'structured-decision',
      diagnostics: [
        { position: 0, kind: 'laya', content: Array.from(new TextEncoder().encode(raw)), recordedAt: 'now' },
      ] }] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('9');
  await screen.findByText('Technical details');
  fireEvent.click(screen.getByText('Technical details'));
  expect((await screen.findByLabelText('laya diagnostic')).textContent).toBe(raw);
  expect(screen.getByText(layaEndpoint)).toBeTruthy();
  expect(screen.getByText(/may be stored/i)).toBeTruthy();
});

test('a ready free-tier Provider unlocks Evaluation start without Jev', async () => {
  const ready: Diagnostic[] = [{ ...missing, status: 'ready' },
    { id: 'opencode', status: 'missing', message: 'Install OpenCode for documents only.' },
    { id: 'jev', status: 'missing', message: 'Enter your Jev API key in setup.' },
    { id: 'clef-flash', status: 'ready', message: 'clef-flash authenticated successfully.' },
    { id: 'postgres', status: 'unavailable', message: 'Start the local PostgreSQL service.' },
    { id: 'migrations', status: 'missing', message: 'Save valid local settings before verifying Evaluation storage; migrations apply automatically.' },
  ];
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return ready;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Senior engineer posting' } });
  expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false);
});

test('Defaults saves both selections together, independently of canceled dialog edits', async () => {
  window.location.hash = '#/settings';
  persisted = jevConfig;
  render(<App />);
  const form = within(screen.getByRole('form', { name: 'Defaults' }));
  const provider = form.getByLabelText<HTMLSelectElement>('Evaluation provider');
  await waitFor(() => expect(provider.disabled).toBe(false));
  fireEvent.change(provider, { target: { value: 'local' } });
  fireEvent.change(form.getByLabelText('New documents'), { target: { value: 'opencode' } });
  expect(form.getByText('Offline · Evidence stays on this device.')).toBeTruthy();
  const dialog = within(await openSettingsDialog(decisionCard, 'Decision engine'));
  expect(dialog.getByLabelText<HTMLSelectElement>('Evaluation provider').value).toBe('jev');
  fireEvent.change(dialog.getByLabelText('Decision-engine key'), { target: { value: 'discard' } });
  closeSettingsDialog('Cancel');
  expect(provider.value).toBe('local');
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  fireEvent.click(form.getByRole('button', { name: 'Save defaults' }));
  await screen.findByRole('button', { name: 'Decision engine Local' });
  expect(persisted).toMatchObject({ repository: jevConfig.repository, decisionProvider: 'local',
    decisionEndpoint: 'http://127.0.0.1:8080/v1/systemone', documentGenerator: 'opencode' });
  expect(invoke).not.toHaveBeenCalledWith('save_decision_key', expect.anything());
});

test('Defaults requires consent before switching to the community endpoint', async () => {
  const layaEndpoint = 'https://api.laya.community/v1/systemone';
  window.location.hash = '#/settings';
  persisted = jevConfig;
  render(<App />);
  const provider = screen.getByLabelText<HTMLSelectElement>('Evaluation provider');
  await waitFor(() => expect(provider.disabled).toBe(false));
  fireEvent.change(provider, { target: { value: 'laya' } });
  fireEvent.click(screen.getByRole('button', { name: 'Not now' }));
  expect(provider.value).toBe('jev');
  fireEvent.change(provider, { target: { value: 'laya' } });
  fireEvent.click(screen.getByRole('button', { name: 'Accept and use community' }));
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Save defaults' }));
  await screen.findByRole('button', { name: 'Decision engine Laya' });
  expect(persisted).toMatchObject({ decisionProvider: 'laya', decisionEndpoint: layaEndpoint, communityConsentEndpoint: layaEndpoint });
});

test('launches the Settings overview with six cards and separate actionable first-run checks', async () => {
  window.location.hash = '#/settings';
  render(<App />);
  expect(screen.getByRole('heading', { name: 'Settings' })).toBeTruthy();
  expect(screen.getAllByRole('button', { name: /^(Career materials|Decision engine|Document generator|Qualifications|Learning history|Local storage) / })).toHaveLength(6);
  expect(screen.queryByRole('dialog')).toBeNull();
  const checksDialog = await openSettingsDialog(checksButton, checksTitle);
  expect(document.activeElement).toBe(within(checksDialog).getByRole('heading', { name: checksTitle }));
  expect(await screen.findByText(checks[4].message)).toBeTruthy();
  expect(screen.getByText('Install OpenCode for documents only.')).toBeTruthy();
  expect(screen.getByText('Jev authenticated successfully.')).toBeTruthy();
  expect(screen.getByText('Start the local PostgreSQL service.')).toBeTruthy();
  expect(screen.queryByRole('button', { name: /start evaluation/i })).toBeNull();
});

test.each([
  [undefined, 'missing', 'Setup ready', 'Built-in'],
  ['opencode', 'missing', 'Setup needs attention', 'OpenCode'],
  ['opencode', null, 'Setup needs attention', 'OpenCode'],
  ['opencode', 'ready', 'Setup ready', 'OpenCode'],
] as const)('reports readiness for generator %s with OpenCode check %s', async (documentGenerator, status, readiness, summary) => {
  window.location.hash = '#/settings';
  persisted = { ...jevConfig, documentGenerator };
  const baseInvoke = invoke.getMockImplementation()!;
  invoke.mockImplementation(async (command, args) => command === 'run_diagnostics'
    ? checks.flatMap(check => check.id === 'configuration' ? [{ ...check, status: 'ready' }]
      : check.id !== 'opencode' ? [check] : status ? [{ ...check, status }] : [])
    : baseInvoke(command, args));

  render(<App />);
  await screen.findByRole('button', { name: `Document generator ${summary}` });
  await screen.findByRole('button', { name: readiness });
});

test('first-run setup associates source and engine guidance with their controls', async () => {
  window.location.hash = '#/settings';
  render(<App />);
  const foundation = await openSettingsDialog(setupTitle);
  const sources = within(foundation).getByRole('group', { name: 'Local directories' });
  const engine = within(foundation).getByRole('group', { name: 'Decision engine' });
  const repository = within(sources).getByLabelText('General information repository') as HTMLInputElement;
  expect(repository.labels?.[0].htmlFor).toBe(repository.id);
  expect(repository.getAttribute('aria-describedby')).toBe('repository-help');
  expect(within(sources).getByLabelText('Other files').getAttribute('aria-describedby')).toBe('career-material-help');
  expect(within(sources).queryByRole('combobox')).toBeNull();
  const provider = within(engine).getByRole('combobox', { name: 'Decision-engine provider' });
  expect(provider.getAttribute('aria-describedby')).toBe('decision-privacy');
  expect(document.getElementById('decision-privacy')?.textContent).toContain('leave the device');
  expect(within(engine).getByLabelText('Decision-engine key').getAttribute('aria-describedby')).toBe('setup-security');
  const advanced = within(foundation).getByText('Advanced local settings').closest('details')!;
  expect(advanced.open).toBe(false);
  expect(within(advanced).getByLabelText('OpenCode working directory')).toBeTruthy();
});

test.each([
  ['Advanced local settings', setupTitle, setupTitle, 'Save & check setup'],
  [null, /^Local storage /, 'Local storage', 'Save changes'],
] as const)('reveals an invalid port before saving %s', async (section, card, title, saveLabel) => {
  window.location.hash = '#/settings';
  if (title !== setupTitle) persisted = config;
  render(<App />);
  const settings = within(await openSettingsDialog(card, title));
  if (title === setupTitle) fireEvent.change(settings.getByLabelText('General information repository'), { target: { value: config.repository } });
  const disclosure = section && settings.getByText(section).closest('details')!;
  if (disclosure) disclosure.open = true;
  const port = settings.getByRole<HTMLInputElement>('spinbutton', { name: 'Port' });
  const save = settings.getByRole<HTMLButtonElement>('button', { name: saveLabel });
  await waitFor(() => expect(save.disabled).toBe(false));
  fireEvent.change(port, { target: { value: '65536' } });
  if (disclosure) disclosure.open = false;

  fireEvent.click(save);

  expect(port.validity.rangeOverflow).toBe(true);
  if (disclosure) expect(disclosure.open).toBe(true);
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());

  fireEvent.change(port, { target: { value: '65535' } });
  fireEvent.click(save);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('save_config', { config: expect.objectContaining({ dbPort: 65535 }) }));
});

test('Settings chooses the default document generator and saves it with the configuration', async () => {
  window.location.hash = '#/settings';
  persisted = config;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'list_remembered_qualifications') return [];
    if (command === 'run_diagnostics') return checks;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  const group = await openSettingsDialog(/^Document generator /, 'Document generator');
  expect(within(group).queryByLabelText('General information repository')).toBeNull();
  const generator = within(group).getByRole('combobox', { name: 'New documents' }) as HTMLSelectElement;
  expect(Array.from(generator.options, option => [option.value, option.text])).toEqual([['algorithm', 'Built-in'], ['opencode', 'OpenCode']]);
  expect(generator.getAttribute('aria-describedby')).toBe('generator-privacy');
  expect(generator.value).toBe('algorithm');
  expect(document.getElementById('generator-privacy')?.textContent).toBe('CVs and letters stay on this device.');
  fireEvent.change(generator, { target: { value: 'opencode' } });
  expect(document.getElementById('generator-privacy')?.textContent).toBe('OpenCode may send source material to its model provider.');
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_config', { config: { ...config, documentGenerator: 'opencode', careerMaterialPaths: [], englishPrimaryCvPath: config.careerMaterialPaths[0] } });
});

test('saves nonsecret form values, checks, and reloads the saved configuration after remount', async () => {
  window.location.hash = '#/settings';
  const expectedSaved = { ...config, careerMaterialPaths: [], englishPrimaryCvPath: config.careerMaterialPaths[0], decisionProvider: 'gemini', decisionEndpoint: 'https://generativelanguage.googleapis.com/v1beta/decisions' };
  const view = render(<App />);
  await openSettingsDialog(setupTitle);
  fireEvent.change(screen.getByLabelText('General information repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  fireEvent.change(screen.getByLabelText('English Primary CV'), { target: { value: config.careerMaterialPaths[0] } });
  fireEvent.change(screen.getByLabelText('Database'), { target: { value: config.dbName } });
  fireEvent.change(screen.getByLabelText('User'), { target: { value: config.dbUser } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_config', { config: expectedSaved });
  view.unmount();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: persisted, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'list_evaluations') return [];
    if (command === 'list_remembered_qualifications') return [];
    if (command === 'run_diagnostics') return checks;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(careerCard, 'Career materials');
  await waitFor(() => expect((screen.getByLabelText('Read-only folder') as HTMLInputElement).value).toBe(config.repository));
  closeSettingsDialog('Cancel');
  await openSettingsDialog(decisionCard, 'Decision engine');
  expect(within(screen.getByRole('dialog')).getByLabelText<HTMLSelectElement>('Evaluation provider').value).toBe('gemini');
  expect((screen.getByLabelText('Endpoint') as HTMLInputElement).value).toBe(expectedSaved.decisionEndpoint);
  closeSettingsDialog('Cancel');
  await openSettingsDialog(checksButton, checksTitle);
  await screen.findByText(checks[4].message);
  fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
  await screen.findByText('Checks complete');
});

test('reviews the saved source boundary before creating snapshots through the desktop command', async () => {
  window.location.hash = '#/settings';
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'snapshot_sources') return [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(careerCard, 'Career materials');
  fireEvent.click(screen.getByText('Read-only folder'));
  expect(await screen.findByRole('heading', { name: 'Saved source boundary' })).toBeTruthy();
  expect(screen.getByText(config.careerMaterialPaths[0])).not.toBeNull();
  expect(screen.getByLabelText<HTMLInputElement>('English CV').value).toBe(config.careerMaterialPaths[0]);
  expect(invoke).not.toHaveBeenCalledWith('snapshot_sources', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Check selected sources' }));
  expect(await screen.findByText('cv.md - 2 bytes')).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('snapshot_sources', { paths: config.careerMaterialPaths });
});

test('keeps invalid edits visible and never renders raw bridge errors', async () => {
  window.location.hash = '#/settings';
  render(<App />);
  await openSettingsDialog(setupTitle);
  fireEvent.change(screen.getByLabelText('General information repository'), { target: { value: 'relative' } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  vi.mocked(invoke).mockResolvedValueOnce({ id: 'configuration', status: 'invalid', message: 'Choose absolute directories.' });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await waitFor(() => expect(screen.getByRole('status').textContent).toBe('Choose absolute directories.'));
  expect((screen.getByLabelText('General information repository') as HTMLInputElement).value).toBe('relative');
  vi.mocked(invoke).mockRejectedValueOnce(new Error('postgres://user:SECRET@remote/db'));
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText(/Settings could not be saved/);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('browser preview is explicitly disconnected, with no backend calls or pretend persistence', async () => {
  window.location.hash = '#/settings';
  vi.mocked(isTauri).mockReturnValue(false);
  render(<App />);
  expect(await screen.findByText(/Browser preview only/)).toBeTruthy();
  for (const [card, field] of [[careerCard, 'Read-only folder'], [decisionCard, 'Evaluation provider'], [/^Local storage /, 'PostgreSQL host']] as const) {
    const dialog = await openSettingsDialog(card, /Career materials|Decision engine|Local storage/);
    expect(within(dialog).getByLabelText(field).closest('fieldset')?.disabled).toBe(true);
    expect(within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Save changes' }).disabled).toBe(true);
    closeSettingsDialog('Cancel');
  }
  expect(invoke).not.toHaveBeenCalled();
});

test('Settings summarizes qualifications and opens a searchable dialog with durable removal', async () => {
  window.location.hash = '#/settings';
  let qualifications = [
    { normalizedStatement: 'german b2', verdict: 'have', updatedAt: '2026-09-21 12:30:00+00' },
    { normalizedStatement: 'rust systems', verdict: 'have_not', updatedAt: '2026-09-22 09:15:00+00' },
    { normalizedStatement: 'sql systems', verdict: 'partially_have', updatedAt: '2026-09-25 09:15:00+00' },
  ];
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_remembered_qualifications') return qualifications;
    if (command === 'delete_remembered_qualification') {
      qualifications = qualifications.filter(item => item.normalizedStatement !== (args as { statement: string }).statement);
      return;
    }
    throw new Error('Unexpected command');
  });
  const view = render(<App />);
  await screen.findByRole('button', { name: 'Qualifications 3 saved' });
  expect(screen.queryByRole('region', { name: 'Remembered Qualifications' })).toBeNull();
  await openSettingsDialog(qualificationCard, 'Qualifications');
  const panel = within(await screen.findByRole('region', { name: 'Remembered Qualifications' }));
  await panel.findByRole('list', { name: '3 saved · 1 Have · 1 Partially have · 1 Have not' });
  await panel.findByText('german b2');
  const rows = panel.getAllByRole('listitem');
  expect(rows).toHaveLength(3);
  expect(within(rows[0]).getByText('Have')).toBeTruthy();
  expect(within(rows[0]).getByText('2026-09-21')).toBeTruthy();
  expect(within(rows[1]).getByText('Have not')).toBeTruthy();
  expect(within(rows[1]).getByText('2026-09-22')).toBeTruthy();
  expect(within(rows[2]).getByText('Partially have')).toBeTruthy();
  fireEvent.change(panel.getByRole('searchbox', { name: 'Search qualifications' }), { target: { value: 'RUST' } });
  expect(panel.queryByText('german b2')).toBeNull();
  expect(panel.getByText('rust systems')).toBeTruthy();
  fireEvent.change(panel.getByRole('searchbox'), { target: { value: '' } });
  fireEvent.click(panel.getByRole('button', { name: 'Remove german b2' }));
  await waitFor(() => expect(panel.queryByText('german b2')).toBeNull());
  expect(invoke).toHaveBeenCalledWith('delete_remembered_qualification', { statement: 'german b2' });
  expect(panel.getByText('rust systems')).toBeTruthy();
  closeSettingsDialog();
  expect(screen.getByRole('button', { name: 'Qualifications 2 saved' })).toBeTruthy();
  view.unmount();
  render(<App />);
  await openSettingsDialog(qualificationCard, 'Qualifications');
  await screen.findByText('rust systems');
  expect(screen.queryByText('german b2')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Remove rust systems' }));
  await waitFor(() => expect(screen.queryByText('rust systems')).toBeNull());
  fireEvent.click(screen.getByRole('button', { name: 'Remove sql systems' }));
  expect(await screen.findByText('Nothing saved')).toBeTruthy();
});

test('Settings recovers a failed qualification load and refreshes newly remembered entries', async () => {
  window.location.hash = '#/settings';
  let available = false;
  let qualifications: { normalizedStatement: string; verdict: string; updatedAt: string }[] = [];
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_remembered_qualifications') {
      if (!available) throw new Error('postgres://user:SECRET@localhost/db');
      return qualifications;
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(qualificationCard, 'Qualifications');
  await screen.findByText('Remembered Qualifications could not be loaded. Check PostgreSQL and refresh.');
  expect(screen.queryByText('Nothing saved')).toBeNull();
  expect(document.body.textContent).not.toContain('SECRET');
  available = true;
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await screen.findByText('Nothing saved');
  qualifications = [{ normalizedStatement: 'german b2', verdict: 'have', updatedAt: '2026-09-21 12:30:00+00' }];
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  expect(await screen.findByText('german b2')).toBeTruthy();
  expect(screen.queryByText(/could not be loaded/)).toBeNull();
});

test('Settings waits for qualification removal, preserves failed entries, and allows retry', async () => {
  window.location.hash = '#/settings';
  let rejectRemoval: (error: Error) => void = () => {};
  let fail = true;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_remembered_qualifications') return [{ normalizedStatement: 'german b2', verdict: 'have', updatedAt: '2026-09-21 12:30:00+00' }];
    if (command === 'delete_remembered_qualification') {
      if (fail) return new Promise((_, reject) => { rejectRemoval = reject; });
      return;
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(qualificationCard, 'Qualifications');
  const remove = await screen.findByRole('button', { name: 'Remove german b2' });
  fireEvent.click(remove);
  expect(screen.getByText('german b2')).toBeTruthy();
  expect((remove as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Refresh' }) as HTMLButtonElement).disabled).toBe(true);
  await act(async () => rejectRemoval(new Error('postgres://user:SECRET@localhost/db')));
  await screen.findByText('Remembered Qualification could not be removed. Check PostgreSQL and try again.');
  expect(screen.getByText('german b2')).toBeTruthy();
  expect(document.body.textContent).not.toContain('SECRET');
  expect((remove as HTMLButtonElement).disabled).toBe(false);
  fail = false;
  fireEvent.click(remove);
  await screen.findByText('Nothing saved');
});

test('strength and gap corrections can be undone and submit opposite verdicts together', async () => {
  const report = { score: 60, recommendation: 'Good match', strengths: ['SQL'], gaps: ['Rust'],
    criteria: [{ title: 'SQL', status: 'meets', weight: 60 }, { title: 'Rust', status: 'misses', weight: 40 }],
    uncertainty: [], conflicts: [], actions: [], sources: [] };
  const evaluation = { id: '1', posting: 'SQL and Rust', lifecycle: 'accepted', acceptedReport: report,
    reportRunId: '1', createdAt: 'now', snapshots: [], runs: [{ id: '1', lifecycle: 'completed' }], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation' || command === 'recalculate_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('1');
  const remove = await screen.findByRole('button', { name: 'Remove strength: SQL' });
  const save = screen.getByRole('button', { name: 'Recalculate' });
  fireEvent.click(remove);
  fireEvent.click(screen.getByRole('button', { name: 'Undo correction: SQL' }));
  expect(save.hasAttribute('disabled')).toBe(true);
  fireEvent.click(remove);
  fireEvent.click(screen.getByRole('button', { name: 'Remove gap: Rust' }));
  expect(invoke).not.toHaveBeenCalledWith('recalculate_evaluation', expect.anything());
  fireEvent.click(save);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('recalculate_evaluation', {
    evaluation_id: '1', prior_run_id: '1', confirmations: [
      { criterionIndex: 0, verdict: 'have_not' }, { criterionIndex: 1, verdict: 'have' },
    ],
  }));
});

test.each([
  ['have', 'I have this', 'meets', 100],
  ['partially_have', 'I partially have this', 'partially_meets', 50],
  ['have_not', "I don't have this", 'misses', 0],
] as const)('a %s suggestion needs explicit confirmation and Recalculate to promote its phrasing', async (verdict, label, status, score) => {
  const title = 'German B2 certification';
  const criterion = { title, weight: 100, status: 'unknown', rationale: 'No evidence.', evidence: [],
    suggestion: { statement: 'german b2', verdict } };
  const report = { score: 0, recommendation: 'Insufficient evidence', criteria: [criterion], strengths: [], gaps: [],
    uncertainty: [title], conflicts: [], actions: [`Verify evidence for: ${title}`], sources: [] };
  const originalRun = { id: '1', lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'jev', effort: 'structured-decision' };
  const evaluation = { id: '1', posting: title, lifecycle: 'accepted', acceptedReport: report, reportRunId: '1',
    createdAt: 'now', snapshots: [], runs: [originalRun], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation') return evaluation;
    if (command === 'recalculate_evaluation') return { ...evaluation, reportRunId: '2',
      runs: [originalRun, { ...originalRun, id: '2', priorRunId: '1' }],
      acceptedReport: { ...report, score, uncertainty: [], actions: [],
        criteria: [{ title, weight: 100, status, rationale: 'Confirmed by you.', evidence: [],
          qualification: { verdict, source: 'confirmed_by_you' } }] } };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('1');
  await openEvidence(title);
  await screen.findByText('suggested from memory — confirm');
  expect(screen.getByText(/Remembered statement: german b2/)).toBeTruthy();
  expect(screen.getByText('Unknown', { exact: true })).toBeTruthy();
  expect(screen.queryByText('remembered', { exact: true })).toBeNull();
  const suggestion = within(screen.getByRole('group', { name: `Suggested from memory: ${title}` }));
  fireEvent.click(suggestion.getByRole('button', { name: `Confirm: ${label}` }));
  expect(suggestion.getByText(`Pending: ${label}`)).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('recalculate_evaluation', expect.anything());
  expect(invoke).not.toHaveBeenCalledWith('remember_qualification', expect.anything());
  fireEvent.click(suggestion.getByRole('button', { name: 'Undo' }));
  expect((screen.getByRole('button', { name: 'Recalculate' }) as HTMLButtonElement).disabled).toBe(true);
  const uncertainty = within(screen.getByRole('group', { name: `Review saved match: ${title}` }));
  fireEvent.click(uncertainty.getByRole('button', { name: label }));
  expect(suggestion.getByRole('button', { name: `Confirm: ${label}` }).getAttribute('aria-pressed')).toBe('true');
  expect(uncertainty.getByRole('button', { name: label }).getAttribute('aria-pressed')).toBe('true');
  fireEvent.click(screen.getByRole('button', { name: 'Recalculate' }));
  await screen.findByText('Recalculated in Run 2. Your qualifications are remembered.');
  expect(invoke).toHaveBeenCalledWith('recalculate_evaluation', {
    evaluation_id: '1', prior_run_id: '1', confirmations: [{ criterionIndex: 0, verdict }],
  });
  expect(screen.queryByText('suggested from memory — confirm')).toBeNull();
  expect(screen.getByText('confirmed by you', { exact: true })).toBeTruthy();
  expect(screen.getByText(`${score} / 100 possible points`)).toBeTruthy();
  if (verdict === 'partially_have') expect(screen.getByText(/You confirmed you partially have this qualification/)).toBeTruthy();
});

test('confirmations share pending choices, undo, survive save failure, and recalculate into a linked Run', async () => {
  const report = {
    score: 0, recommendation: 'Insufficient evidence',
    criteria: ['German B2', 'Rust systems'].map(title => ({ title, weight: 50, status: 'unknown', rationale: 'No evidence.', evidence: [] })),
    strengths: [], gaps: [], uncertainty: ['German B2', 'Rust systems'], conflicts: [],
    actions: ['Verify evidence for: German B2', 'Verify evidence for: Rust systems', 'unsupported-binary: provide text'], sources: [],
  };
  const originalRun = { id: '1', lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'jev', effort: 'structured-decision' };
  const evaluation = { id: '1', posting: 'Requirements', lifecycle: 'accepted', acceptedReport: report, reportRunId: '1',
    createdAt: 'now', snapshots: [], runs: [originalRun], documents: [] };
  let fail = true;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation') return evaluation;
    if (command === 'recalculate_evaluation') {
      if (fail) throw new Error('SECRET');
      return { ...evaluation, reportRunId: '2', acceptedReport: { ...report, score: 50, recommendation: 'Partial match',
        criteria: report.criteria.map((criterion, index) => ({ ...criterion, status: index === 0 ? 'meets' : 'misses',
          rationale: 'Confirmed by you.', qualification: { verdict: index === 0 ? 'have' : 'have_not', source: 'confirmed_by_you' } })),
        strengths: ['German B2'], gaps: ['Rust systems'], uncertainty: [], actions: ['unsupported-binary: provide text'] },
        runs: [originalRun, { ...originalRun, id: '2', priorRunId: '1', diagnostics: [{ position: 0, kind: 'confirmations', content: [], recordedAt: 'now' }] }] };
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('1');
  expect(screen.queryByRole('group', { name: 'Actions: Verify evidence for: German B2' })).toBeNull();
  expect(screen.queryByRole('heading', { name: 'Actions' })).toBeNull();
  const uncertainty = within(await screen.findByRole('group', { name: 'Uncertainty: German B2' }));
  const rust = within(screen.getByRole('group', { name: 'Uncertainty: Rust systems' }));
  const recalculate = screen.getByRole('button', { name: 'Recalculate' }) as HTMLButtonElement;
  expect(recalculate.disabled).toBe(true);
  fireEvent.click(uncertainty.getByRole('button', { name: 'I have this' }));
  expect(uncertainty.getByRole('button', { name: 'I have this' }).getAttribute('aria-pressed')).toBe('true');
  fireEvent.click(uncertainty.getByRole('button', { name: "I don't have this" }));
  expect(uncertainty.getByText("Pending: I don't have this")).toBeTruthy();
  fireEvent.click(uncertainty.getByRole('button', { name: 'Undo' }));
  expect(recalculate.disabled).toBe(true);
  expect(uncertainty.queryByRole('button', { name: 'Undo' })).toBeNull();
  fireEvent.click(uncertainty.getByRole('button', { name: 'I have this' }));
  fireEvent.click(rust.getByRole('button', { name: "I don't have this" }));
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'remember_qualification' || command === 'recalculate_evaluation')).toBe(false);
  fireEvent.click(recalculate);
  await screen.findByText(/Recalculation could not be saved/);
  expect(document.body.textContent).not.toContain('SECRET');
  expect(uncertainty.getByText('Pending: I have this')).toBeTruthy();
  fail = false;
  fireEvent.click(recalculate);
  await screen.findByText('Recalculated in Run 2. Your qualifications are remembered.');
  expect(invoke).toHaveBeenCalledWith('recalculate_evaluation', { evaluation_id: '1', prior_run_id: '1', confirmations: [
    { criterionIndex: 0, verdict: 'have' }, { criterionIndex: 1, verdict: 'have_not' },
  ] });
  expect(screen.getByText('Partial match')).toBeTruthy();
  expect(within(screen.getByRole('heading', { name: /Run 2/ }).closest('li')!).getByText('recalculates Run 1')).toBeTruthy();
  expect(screen.queryByText(/Pending:/)).toBeNull();
  expect(within(await openEvidence('German B2')).getByText('confirmed by you')).toBeTruthy();
  expect(within(await openEvidence('Rust systems')).getByText('confirmed by you')).toBeTruthy();
  expect(report.criteria[0].status).toBe('unknown');
});

test('authoring both origins preserves pending Confirmations and participates in active-work exclusion', async () => {
  let finishGeneration!: (documents: unknown) => void;
  const evaluation = { id: '40', posting: 'Rust engineer', lifecycle: 'accepted', reportRunId: '41', createdAt: 'now', snapshots: [], runs: [], documents: [],
    acceptedReport: { score: 0, recommendation: 'Insufficient evidence', criteria: [{ title: 'German B2', weight: 100, status: 'unknown', rationale: 'Unknown', evidence: [] }],
      strengths: [], gaps: [], uncertainty: ['German B2'], conflicts: [], actions: [], sources: [] } };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') return evaluation;
    if (command === 'generate_documents') return new Promise(resolve => { finishGeneration = resolve; });
    if (command === 'generate_documents_direct') return { documents: [{ kind: 'cv', content: '# Direct CV' }], explanation: null };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  await openEvaluationInMain(evaluation.id);
  fireEvent.click(await screen.findByRole('button', { name: 'I have this' }));
  await clickGenerate('Generate CV');
  expect((screen.getByRole('button', { name: 'Recalculate' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'I have this' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByText('Pending: I have this')).toBeTruthy();
  await act(async () => finishGeneration([{ id: '42', kind: 'cv', content: '# Saved CV', generatedContent: '# Saved CV', updatedAt: 'now' }]));
  expect((screen.getByRole('button', { name: 'Recalculate' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Frontend engineer' } });
  await clickGenerate('Generate tailored CV');
  await screen.findByDisplayValue('# Direct CV');
  expect(screen.getByText('Pending: I have this')).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  expect(screen.getByDisplayValue('# Saved CV')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'I have this' }).getAttribute('aria-pressed')).toBe('true');
  expect((screen.getByRole('button', { name: 'Recalculate' }) as HTMLButtonElement).disabled).toBe(false);
  expect(invoke).not.toHaveBeenCalledWith('recalculate_evaluation', expect.anything());
});

test('pending confirmations reset when another Evaluation is selected', async () => {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation') return { id: (args as { evaluation_id: string }).evaluation_id, posting: 'Requirements', lifecycle: 'accepted', reportRunId: '1',
      createdAt: 'now', snapshots: [], runs: [], documents: [], acceptedReport: {
        score: 0, recommendation: 'Insufficient evidence', criteria: [{ title: 'German B2', weight: 100, status: 'unknown', rationale: 'Unknown', evidence: [] }],
        strengths: [], gaps: [], uncertainty: ['German B2'], conflicts: [], actions: [], sources: [],
      } };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('1');
  fireEvent.click(await screen.findByRole('button', { name: 'I have this' }));
  expect(screen.getByText('Pending: I have this')).toBeTruthy();
  const evidence = within(await openEvidence('German B2'));
  expect(evidence.getByRole('button', { name: 'I have this' }).getAttribute('aria-pressed')).toBe('true');
  fireEvent.click(screen.getByRole('link', { name: '← All requirements' }));
  fireEvent.click(screen.getByRole('link', { name: '← Evaluation overview' }));
  expect(screen.getByText('Pending: I have this')).toBeTruthy();
  await openEvaluationInMain('2');
  await screen.findByText(/Evaluation accepted. Its frozen inputs/);
  expect(screen.queryByText('Pending: I have this')).toBeNull();
  expect((screen.getByRole('button', { name: 'Recalculate' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('link', { name: 'New evaluation' }));
  expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
  expect((screen.getByRole('textbox', { name: 'Job posting' }) as HTMLTextAreaElement).value).toBe('');
});

test('a stale Evaluation load never overwrites a newer selection', async () => {
  let resolveFirst!: (value: unknown) => void;
  const first = new Promise(resolve => { resolveFirst = resolve; });
  const makeEval = (id: string, score: number, recommendation: string) => ({ id, posting: 'Requirements', lifecycle: 'accepted', reportRunId: '1',
    createdAt: 'now', snapshots: [], runs: [], documents: [], acceptedReport: {
      score, recommendation, criteria: [{ title: 'German B2', weight: 100, status: 'unknown', rationale: 'Unknown', evidence: [] }],
      strengths: [], gaps: [], uncertainty: ['German B2'], conflicts: [], actions: [], sources: [],
    } });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation') {
      const id = (args as { evaluation_id: string }).evaluation_id;
      if (id === '1') return first;
      return makeEval('2', 22, 'Second report');
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  const call = await waitFor(() => {
    const found = vi.mocked(listen).mock.calls.find(([event]) => event === OPEN_EVALUATION_EVENT);
    expect(found).toBeTruthy();
    return found as unknown as [string, (event: { payload: { evaluation_id: string } }) => void];
  });
  call[1]({ payload: { evaluation_id: '1' } });
  call[1]({ payload: { evaluation_id: '2' } });
  await screen.findByText('Second report');
  resolveFirst(makeEval('1', 11, 'First report'));
  await act(async () => {});
  expect(screen.getByText('Second report')).toBeTruthy();
  expect(screen.queryByText('First report')).toBeNull();
});

test('submits a full session report without Postgres, keeps provenance on retry, and drops it on remount', async () => {
  const report = {
    score: 100, recommendation: 'Strong match',
    criteria: [{ title: 'Relevant experience', weight: 100, status: 'meets', rationale: 'The frozen source supports the requirement.',
      evidence: [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt: 'Frozen excerpt.', url: null }] }],
    strengths: ['Relevant experience'], gaps: [], uncertainty: [], conflicts: [], actions: ['Confirm scope in interview'], sources: [],
  };
  const evaluation = { id: 'session-evaluation', posting: 'Senior engineer posting', lifecycle: 'accepted', acceptedReport: report, reportRunId: 'session-run-1', createdAt: 'now',
    snapshots: [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }],
    runs: [{ id: 'session-run-1', lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'fake-jev', effort: 'structured-decision' }], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: { ...config, documentGenerator: 'opencode' }, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return evaluation;
    if (command === 'retry_evaluation') return { ...evaluation, runs: [...evaluation.runs, { id: 'session-run-2', priorRunId: 'session-run-1', lifecycle: 'failed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'unresolved', effort: 'structured-decision', diagnostics: [] }] };
    if (command === 'list_evaluations') return [];
    if (command === 'generate_documents') throw { code: 'opencode_unavailable', message: 'SECRET must not render' };
    throw new Error('Unexpected command');
  });
  const view = render(<App />);
  expect(await screen.findByRole('heading', startHeading)).toBeTruthy();
  expect(screen.queryByText('New brief')).toBeNull();
  expect(screen.getByText('Job posting', { selector: 'label' })).toBeTruthy();
  expect(screen.queryByRole('group', { name: 'Evaluation version' })).toBeNull();
  expect(screen.queryByText(/Uses the saved source boundary only/)).toBeNull();
  const start = screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement;
  expect(start.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Senior engineer posting' } });
  expect(start.disabled).toBe(false);
  fireEvent.click(start);
  expect(await screen.findByText('Strong match')).toBeTruthy();
  await openEvidence('Relevant experience');
  expect(screen.getByRole('heading', { name: 'Relevant experience' })).toBeTruthy();
  expect(screen.getByText(/Requirement 01 · 100% of overall score/)).toBeTruthy();
  expect(screen.getByText(/frozen source supports/)).toBeTruthy();
  expect(screen.getAllByText('Frozen excerpt.').length).toBe(2);
  expect(screen.getByText('Read-only copies held in memory for this session only.')).toBeTruthy();
  expect(screen.getByText(/Session work is discarded on restart\./)).toBeTruthy();
  fireEvent.click(screen.getByRole('link', { name: '← All requirements' }));
  fireEvent.click(screen.getByRole('link', { name: '← Evaluation overview' }));
  expect(screen.getByText('Evaluation · Run session-run-1')).toBeTruthy();
  expect(screen.getByText('Accepted · fake-jev · structured-decision')).toBeTruthy();
  expect(screen.queryByLabelText('Selected Evaluation')).toBeNull();
    expect(invoke).toHaveBeenCalledWith('start_evaluation', {
      posting: 'Senior engineer posting', paths: config.careerMaterialPaths, timeout_ms: null, on_event: {},
    });
    fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', {
      evaluation_id: 'session-evaluation', prior_run_id: 'session-run-1', timeout_ms: null, on_event: {},
    }));
    expect(await screen.findByText(/retries Run session-run-1/)).toBeTruthy();
    expect(screen.getByText('Evaluation · Run session-run-1')).toBeTruthy();
    expect(screen.getByText('Accepted · fake-jev · structured-decision')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Generate CV' }));
    expect((screen.getByRole('button', { name: 'Generate CV' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole('button', { name: 'Generate CV' }).title).toBe('Connect OpenCode to generate documents');
    expect(invoke).not.toHaveBeenCalledWith('generate_documents', expect.anything());
    expect(screen.queryByRole('button', { name: 'Replace CV' })).toBeNull();
    expect(document.body.textContent).not.toContain('SECRET');

    fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
    await screen.findByText(/No Evaluations saved yet/);
    expect(screen.queryByText(/Local history is unavailable/)).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
    expect(screen.getByText('Strong match')).toBeTruthy();
    await openEvidence('Relevant experience');
    expect(screen.getAllByText('Frozen excerpt.')).toHaveLength(2);

    view.unmount();
    render(<App />);
    await screen.findByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' });
    expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
    expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('');
    fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
    await screen.findByText(/No Evaluations saved yet/);
    expect(screen.queryByText(/Local history is unavailable/)).toBeNull();
  });

test('explains requirement weights and verdicts with readable previews and intact source context', async () => {
  const excerpt = '# ABOUT ME\nContact: personal@example.com\nI enjoy hiking.\n# WORK EXPERIENCE\n- Built **TypeScript** and React interfaces.\n- Integrated [RESTful APIs](https://example.com) with Node.js.\n- No distributed systems experience.\n' + 'Unrelated background. '.repeat(40);
  const titles = ['Strong experience with TypeScript and modern frontend development', 'Experience building RESTful APIs and distributed systems', 'Distributed systems experience', 'German B2', 'Conflicting experience'];
  const criteria = ['meets', 'partially_meets', 'misses', 'unknown', 'conflicts'].map((status, index) => ({
    title: titles[index], weight: index < 2 ? 19 : 20, status,
    rationale: 'Selected career material contains evidence relevant to this requirement.',
    evidence: status === 'unknown' ? [] : [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt, url: null }],
  }));
  const report = { score: 30, recommendation: 'Weak match', criteria: [...criteria, {
    title: 'Accessible interfaces', weight: 2, status: 'partially_meets', rationale: 'The portfolio shows related work.',
    evidence: [{ kind: 'external', source: 'Portfolio', excerpt: 'Built inclusive products.', url: 'https://example.com' }],
  }], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const original = JSON.stringify(report);
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation') return { id: '1', posting: 'Requirements', lifecycle: 'accepted', createdAt: 'now',
      acceptedReport: report, snapshots: [], runs: [], documents: [] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('1');
  fireEvent.click(await screen.findByRole('link', { name: /Requirements & why they match/ }));
  const filters = within(screen.getByRole('group', { name: 'Filter requirement results' }));
  for (const name of ['All · 6', 'Partial · 2', 'Meets · 1', 'Unknown · 1', 'Misses · 1', 'Conflicts · 1']) expect(filters.getByRole('button', { name })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Expand all shown' }));
  expect(document.querySelectorAll('.row[open]')).toHaveLength(6);
  fireEvent.click(filters.getByRole('button', { name: 'Unknown · 1' }));
  expect(document.querySelectorAll('.row:not([hidden])')).toHaveLength(1);
  fireEvent.click(screen.getByRole('button', { name: 'Collapse all shown' }));
  expect(document.querySelectorAll('.row[open]')).toHaveLength(5);
  fireEvent.click(filters.getByRole('button', { name: 'All · 6' }));
  const meets = await openEvidence(titles[0]);
  expect(within(meets).getByText('Requirement 01 · 19% of overall score')).toBeTruthy();
  expect(within(meets).getByText('19 / 19 possible points')).toBeTruthy();
  expect(within(meets).getByText(/meet the whole requirement/)).toBeTruthy();
  expect(meets.querySelector('blockquote')?.textContent).toBe('Built TypeScript and React interfaces.');
  expect(within(meets).getByText('cv.md')).toBeTruthy();
  expect(within(meets).getByText('CV / career materials')).toBeTruthy();
  const details = meets.querySelector('.evidence-list details') as HTMLDetailsElement;
  expect(details.open).toBe(false);
  fireEvent.click(within(meets).getByText('View full cited passage and source'));
  expect(details.open).toBe(true);
  expect(details.querySelector('blockquote')?.textContent).toBe(excerpt);
  expect(within(details).getByText(config.careerMaterialPaths[0])).toBeTruthy();
  const partial = await openEvidence(titles[1]);
  expect(within(partial).getByText('9.5 / 19 possible points')).toBeTruthy();
  expect(within(partial).getByText(/insufficient to confirm the whole requirement/)).toBeTruthy();
  expect(partial.querySelector('blockquote')?.textContent).toBe('Integrated RESTful APIs with Node.js.No distributed systems experience.');
  const misses = await openEvidence(titles[2]);
  expect(within(misses).getByText(/Missing information alone does not count as a failure/)).toBeTruthy();
  expect(misses.querySelector('blockquote')?.textContent).toBe('No distributed systems experience.');
  const unknown = await openEvidence(titles[3]);
  expect(within(unknown).getByText(/This does not mean you lack the qualification/)).toBeTruthy();
  expect(unknown.querySelector('blockquote')).toBeNull();
  expect(within(await openEvidence(titles[4])).getByText(/contradictory evidence/)).toBeTruthy();
  for (const title of titles.slice(2)) expect(within(await openEvidence(title)).getByText('0 / 20 possible points')).toBeTruthy();
  const external = await openEvidence('Accessible interfaces');
  expect(within(external).getByText(/Source passage preview/)).toBeTruthy();
  expect(within(external).getByText(/The portfolio shows related work/)).toBeTruthy();
  expect(within(external).getByRole('link').getAttribute('href')).toBe('https://example.com');
  expect(JSON.stringify(report)).toBe(original);
});

test.each(['v1', 'v2'])('shows remembered qualification badges in a saved %s report', async version => {
  const criterion = { title: 'German B2', weight: 100, status: 'meets', rationale: 'Your saved verdict resolves this requirement.',
    evidence: [], qualification: { source: 'remembered', verdict: 'have' } };
  const evaluation = { id: '27', posting: 'German B2', lifecycle: 'accepted', createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '27', lifecycle: 'completed', promptVersion: `evaluation.jev.${version}`, model: 'fake-jev', effort: 'structured-decision' }],
    acceptedReport: { score: 100, recommendation: 'Strong match', criteria: [criterion], strengths: ['German B2'], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] } };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('27');
  await openEvidence('German B2');
  expect(await screen.findByText('Saved correction')).toBeTruthy();
  expect(screen.queryByText(/V1|V2/)).toBeNull();
  expect(screen.getByText('Meets')).toBeTruthy();
  expect(screen.queryByText(/Unknown: no supporting excerpt/)).toBeNull();
});

test.each([
  ['confirmed by you', 'confirmed_by_you', 'Ability to build APIs.', undefined, 'ability to build apis'],
  ['Saved correction', 'remembered', undefined, undefined, 'ability to build apis'],
  ['Saved correction', 'remembered', 'Ability to build APIs.', 'exact', 'ability to build apis'],
  ['Saved correction', 'remembered', 'experience designing rest apis', 'semantic', 'experience designing rest apis'],
  ['suggested from memory — confirm', undefined, 'experience designing rest apis', undefined, 'experience designing rest apis'],
] as const)('opens stored qualifications from %s (%s, %s, %s)', async (badge, source, statement, matchKind, savedStatement) => {
  const title = 'Ability to build APIs.';
  const criterion = { title, weight: 100, status: 'partially_meets', rationale: 'Your answer.', evidence: [],
    qualification: source ? { source, verdict: 'partially_have', statement, matchKind } : undefined,
    suggestion: source ? undefined : { statement, verdict: 'partially_have' } };
  const evaluation = { id: '27', reportRunId: '27', posting: title, lifecycle: 'accepted', createdAt: 'now', snapshots: [], documents: [], runs: [],
    acceptedReport: { score: 50, recommendation: 'Partial match', criteria: [criterion], strengths: [], gaps: [], uncertainty: [title], conflicts: [], actions: [], sources: [] } };
  const original = JSON.stringify(evaluation);
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation') return evaluation;
    if (command === 'list_remembered_qualifications') return [
      { normalizedStatement: savedStatement, verdict: 'partially_have', updatedAt: '2026-09-21 12:30:00+00' },
      { normalizedStatement: 'german b2', verdict: 'have', updatedAt: '2026-09-22 09:15:00+00' },
    ];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('27');
  const row = await openEvidence(title);
  const controls = within(screen.getByRole('group', { name: `Review saved match: ${title}` }));
  const confirm = controls.getByRole('button', { name: "I don't have this" });
  await waitFor(() => expect((confirm as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(confirm);
  fireEvent.click(within(row).getByRole('button', { name: badge }));
  const panel = within(await screen.findByRole('region', { name: 'Remembered Qualifications' }));
  await panel.findByText(savedStatement);
  expect(screen.getByRole('dialog', { name: 'Qualifications' })).toBeTruthy();
  expect((panel.getByRole('searchbox', { name: 'Search qualifications' }) as HTMLInputElement).value).toBe(savedStatement);
  expect(panel.getByText('Partially have')).toBeTruthy();
  expect(panel.getByText('2026-09-21')).toBeTruthy();
  expect(panel.queryByText('german b2')).toBeNull();
  fireEvent.change(panel.getByRole('searchbox'), { target: { value: '' } });
  expect(panel.getByText('german b2')).toBeTruthy();
  closeSettingsDialog();
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(await screen.findByRole('heading', { name: title })).toBeTruthy();
  expect(within(screen.getByRole('group', { name: `Review saved match: ${title}` })).getByText("Pending: I don't have this")).toBeTruthy();
  expect(JSON.stringify(evaluation)).toBe(original);
  expect(invoke).not.toHaveBeenCalledWith('delete_remembered_qualification', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
  expect(await screen.findByRole('button', { name: qualificationCard })).toBeTruthy();
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('shows the original saved correction behind a semantic match and allows a pending override', async () => {
  const title = 'Strong English communication skills';
  const statement = 'professional working proficiency in english';
  const report = { score: 100, recommendation: 'Strong match', criteria: [{
    title, weight: 100, status: 'meets', rationale: 'Saved correction.', evidence: [],
    qualification: { source: 'remembered', verdict: 'have', statement, matchKind: 'semantic' },
  }], strengths: [title], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return { id: '27', reportRunId: '27', posting: title, lifecycle: 'accepted', createdAt: 'now',
      acceptedReport: report, snapshots: [], runs: [], documents: [] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('27');
  const row = await openEvidence(title);
  expect(within(row).getByText('Saved correction')).toBeTruthy();
  expect(within(row).getByRole('button', { name: `“${statement}”` })).toBeTruthy();
  expect(within(row).getByText(/wording differs/)).toBeTruthy();
  expect(within(row).getByText(/Equivalent meaning/)).toBeTruthy();
  expect(within(row).queryByText('CV / career materials')).toBeNull();
  const controls = within(row).getByRole('group', { name: `Review saved match: ${title}` });
  fireEvent.click(within(controls).getByRole('button', { name: "I don't have this" }));
  expect(within(controls).getByText("Pending: I don't have this")).toBeTruthy();
  expect(within(row).getByText('Meets')).toBeTruthy();
  fireEvent.click(within(controls).getByRole('button', { name: 'Undo' }));
  expect(within(controls).queryByText(/Pending:/)).toBeNull();
});

test('uses the requirement filter for every run and shows its decisions while running and after history reload', async () => {
  const filter = { algorithm: 'cv-relevance.v2', truncated: false, items: [
    { requirement: { id: 'r0', text: 'Rust experience', heading: 'Requirements' }, included: true, reason: 'Retained for comparison.' },
    { requirement: { id: 'r1', text: 'Free lunch', heading: 'Benefits' }, included: false, reason: 'Employer benefit, not a qualification.' },
  ] };
  const evaluation = { id: '2', posting: 'Rust experience\nFree lunch', lifecycle: 'failed', acceptedReport: null, createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '2', priorRunId: null, lifecycle: 'failed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'unresolved', effort: 'structured-decision',
      diagnostics: [{ position: 0, kind: 'requirement_filter', content: Array.from(new TextEncoder().encode(JSON.stringify(filter))), recordedAt: 'now' }] }] };
  let finish!: (value: typeof evaluation) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return new Promise<typeof evaluation>(resolve => { finish = resolve; });
    if (command === 'load_evaluation' || command === 'retry_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  const view = render(<App />);
  await screen.findByRole('heading', startHeading);
  expect(screen.queryByRole('group', { name: 'Evaluation version' })).toBeNull();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  expect(invoke).toHaveBeenCalledWith('start_evaluation', {
    posting: evaluation.posting, paths: config.careerMaterialPaths, timeout_ms: null, on_event: {},
  });
  act(() => { vi.mocked(Channel).mock.calls.at(-1)?.[0]?.({ type: 'requirementsFiltered', contractVersion: 'jobfinder.jev.v1', filter }); });
  expect(await screen.findByText('1 retained · 1 excluded')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'View filter details' })).toBeTruthy();
  expect(screen.queryByText('Retained for comparison.')).toBeNull();
  expect(screen.queryByText('Employer benefit, not a qualification.')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'View filter details' }));
  expect(screen.getByText('Retained for comparison.')).toBeTruthy();
  fireEvent.click(screen.getByText('Excluded items and reasons (1)'));
  expect(screen.getByText('Employer benefit, not a qualification.')).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('open_filter_window');
  expect(screen.getByRole('button', { name: 'Cancel active Run' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Hide filter details' }));
  expect(screen.queryByText('Retained for comparison.')).toBeNull();
  await act(async () => { finish(evaluation); });
  expect(screen.getAllByRole('region', { name: 'Requirement filter' })).toHaveLength(1);
  expect(screen.queryByText('Retained for comparison.')).toBeNull();
  view.unmount();
  vi.mocked(listen).mockClear();
  vi.mocked(emit).mockClear();
  vi.mocked(invoke).mockClear();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation' || command === 'retry_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('2');
  expect(await screen.findByText('1 retained · 1 excluded')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'View filter details' })).toBeTruthy();
  expect(screen.queryByText('Retained for comparison.')).toBeNull();
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe(evaluation.posting);
  fireEvent.click(screen.getByRole('button', { name: 'View filter details' }));
  expect(screen.getByText('Retained for comparison.')).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('open_filter_window');
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', expect.objectContaining({ evaluation_id: '2', prior_run_id: '2' })));
});

test('filter details expand in place without creating a native window', async () => {
  const filter = { algorithm: 'cv-relevance.v2', truncated: false, items: [
    { requirement: { id: 'r0', text: 'Rust experience', heading: 'Requirements' }, included: true, reason: 'Retained for comparison.' },
  ] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'load_evaluation') return { id: '2', posting: 'Rust experience', lifecycle: 'failed', acceptedReport: null,
      createdAt: 'now', snapshots: [], documents: [], runs: [{ id: '2', lifecycle: 'failed', promptVersion: 'evaluation.jev.v2',
        model: 'unresolved', effort: 'structured-decision', diagnostics: [{ position: 0, kind: 'requirement_filter',
          content: Array.from(new TextEncoder().encode(JSON.stringify(filter))), recordedAt: 'now' }] }] };
    if (command === 'open_filter_window') return new Promise(() => {});
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('2');
  fireEvent.click(await screen.findByRole('button', { name: 'View filter details' }));
  expect(screen.getByText('Retained for comparison.')).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('open_filter_window');
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('Rust experience');
});

test('run activity keeps diagnostics collapsed, reveals them on demand, and handles an invalid saved filter', async () => {
  const raw = JSON.stringify({ model: 'jev', answers: { r0: { choice: 'must_have', confidence: 0.95 } } });
  const evaluation = { id: '2', posting: 'Rust experience', lifecycle: 'failed', acceptedReport: null, createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '2', priorRunId: null, lifecycle: 'failed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'jev', effort: 'structured-decision',
      diagnostics: [
        { position: 0, kind: 'requirement_filter', content: [123], recordedAt: 'now' },
        { position: 1, kind: 'jev', content: Array.from(new TextEncoder().encode(raw)), recordedAt: 'now' },
      ] }] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('2');
  await screen.findByText('The saved requirement filter could not be displayed.');
  expect(screen.queryByText(raw)).toBeNull();
  expect(document.querySelector('pre')).toBeNull();
  const toggle = screen.getByText('Technical details');
  expect((toggle.parentElement as HTMLDetailsElement).open).toBe(false);
  fireEvent.click(toggle);
  expect((await screen.findByLabelText('jev diagnostic')).textContent).toBe(raw);
  expect(screen.getByText('structured-decision')).toBeTruthy();
  fireEvent.click(toggle);
  await waitFor(() => expect(screen.queryByText(raw)).toBeNull());
});

test('clef run exposes its raw response under Technical details', async () => {
  const raw = JSON.stringify({ model: 'clef-flash-1', answers: {} });
  const evaluation = { id: '2', posting: 'Rust experience', lifecycle: 'completed', acceptedReport: null, createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '2', priorRunId: null, lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'clef-flash-1',
      provider: 'clef-flash', endpoint: 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/v1/systemone', effort: 'structured-decision',
      diagnostics: [
        { position: 0, kind: 'clef-flash', content: Array.from(new TextEncoder().encode(raw)), recordedAt: 'now' },
      ] }] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('2');
  await screen.findByText('Technical details');
  expect(screen.queryByText(raw)).toBeNull();
  fireEvent.click(screen.getByText('Technical details'));
  expect((await screen.findByLabelText('clef-flash diagnostic')).textContent).toBe(raw);
});

test('run history shows decision-engine identity with Jev fallbacks for legacy runs', async () => {
  const evaluation = { id: '2', posting: 'Rust experience', lifecycle: 'failed', acceptedReport: null, createdAt: 'now', snapshots: [], documents: [],
    runs: [
      { id: '3', priorRunId: null, lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'clef-flash-1',
        provider: 'clef-flash', endpoint: 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/v1/systemone', effort: 'structured-decision', diagnostics: [] },
      { id: '2', priorRunId: null, lifecycle: 'failed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'jev-1.13.0',
        provider: 'custom', endpoint: 'http://127.0.0.1:9/v1/systemone', effort: 'structured-decision', diagnostics: [] },
      { id: '1', priorRunId: null, lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model: 'jev',
        effort: 'structured-decision', diagnostics: [] },
    ] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('2');
  const toggles = await screen.findAllByText('Technical details');
  expect(toggles).toHaveLength(3);
  toggles.forEach(toggle => fireEvent.click(toggle));
  expect(await screen.findByText('http://127.0.0.1:9/v1/systemone')).toBeTruthy();
  expect(screen.getByText('custom')).toBeTruthy();
  expect(await screen.findByText('https://api.typesafe.ai/v1/systemone')).toBeTruthy();
  expect(screen.getByText('jev-1.13.0')).toBeTruthy();
  expect(screen.getByText('clef-flash-1')).toBeTruthy();
  expect(screen.getByText(/Free-tier hosted: selected career text/)).toBeTruthy();
  expect(screen.getByText(/Jev hosted: selected career text/)).toBeTruthy();
});

test('mixed provider history is newest-first and an older Run can be retried without sending edited inputs', async () => {
  const identities: [string, string, string][] = [
    ['jev', 'https://api.typesafe.ai/v1/systemone', 'jev-1.13.0'],
    ['clef-flash', config.decisionEndpoint!, 'clef-flash-1'],
    ['laya', 'https://api.laya.community/v1/systemone', 'laya-1'],
    ['local', 'http://127.0.0.1:8080/v1/systemone', 'Julia-1'],
  ];
  const runs = identities.map(([provider, endpoint, model], index) => ({
    id: String(index + 1), priorRunId: null, lifecycle: 'completed', provider, endpoint, model,
    promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision',
    diagnostics: [{ position: 0, kind: provider, content: Array.from(new TextEncoder().encode(JSON.stringify({ model, answers: {} }))), recordedAt: 'now' }],
  }));
  const evaluation = { id: 'old-evaluation', posting: 'Frozen Rust posting', lifecycle: 'accepted', acceptedReport: null, createdAt: 'then',
    snapshots: [{ sourcePath: 'old-cv.md', content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }], documents: [], runs };
  const retried = { ...evaluation, runs: [...runs, { ...runs[1], id: '5', priorRunId: '1' }] };
  let finishRetry!: (value: typeof retried) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation') return evaluation;
    if (command === 'retry_evaluation') return new Promise(resolve => { finishRetry = resolve; });
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain(evaluation.id);
  await screen.findByText('Run 4');
  const cards = () => Array.from(document.querySelectorAll<HTMLElement>('.run-card'));
  expect(cards().map(card => within(card).getByRole('heading').textContent)).toEqual(['Run 4', 'Run 3', 'Run 2', 'Run 1']);
  expect(screen.queryByLabelText('jev diagnostic')).toBeNull();
  for (const card of cards()) {
    fireEvent.click(within(card).getByText('Technical details'));
    const index = Number(within(card).getByRole('heading').textContent!.split(' ')[1]) - 1;
    const [provider, endpoint, model] = identities[index];
    expect(await within(card).findByText(endpoint)).toBeTruthy();
    expect(within(card).getAllByText(provider).length).toBeGreaterThan(0);
    expect(within(card).getByText(model)).toBeTruthy();
    expect(within(card).getByLabelText(`${provider} diagnostic`).textContent).toBe(JSON.stringify({ model, answers: {} }));
  }
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Edited posting must not be retried' } });
  fireEvent.click(screen.getByRole('button', { name: 'Retry Run 1' }));
  expect((screen.getByRole('button', { name: 'Retry Run 1' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Retry Run 4' }) as HTMLButtonElement).disabled).toBe(true);
  await act(async () => finishRetry(retried));
  await screen.findByText('retries Run 1');
  expect(invoke).toHaveBeenCalledWith('retry_evaluation', { evaluation_id: 'old-evaluation', prior_run_id: '1', timeout_ms: null, on_event: {} });
  expect(cards().map(card => within(card).getByRole('heading').textContent)).toEqual(['Run 5', 'Run 4', 'Run 3', 'Run 2', 'Run 1']);
  fireEvent.click(within(cards()[0]).getByText('Technical details'));
  expect(await within(cards()[0]).findByText(config.decisionEndpoint!)).toBeTruthy();
  expect(within(cards()[0]).getByLabelText('clef-flash diagnostic').textContent).toBe(JSON.stringify({ model: 'clef-flash-1', answers: {} }));
});

test('keeps a failed Evaluation visible without rendering raw bridge errors', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') throw new Error('postgres://user:SECRET@remote/db');
    throw new Error('Unexpected command');
  });
  render(<App />);
  expect(await screen.findByRole('heading', startHeading)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Posting' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText(/could not complete/);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('generation activity cannot change the report producer or the default Evaluation retry target', async () => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const producer = { id: '41', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', model: 'report-model',
    promptVersion: 'evaluation.jev.v5', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  const eligible = { ...producer, id: '42', priorRunId: '41', lifecycle: 'failed' };
  const generation = { ...producer, id: '43', priorRunId: '41', purpose: 'document_generation', model: 'provider/document-model',
    provider: 'opencode', endpoint: 'unknown', effort: 'inherited', promptVersion: 'documents.v2', contractVersion: 'jobfinder.run.v1', durationMs: 120,
    stageTimings: { promptBuildMs: 10, modelRunMs: 100, normalizationMs: 10, persistenceMs: 2 } };
  const evaluation = { id: '40', posting: 'Frozen posting', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [producer, eligible, generation], documents: [
      { id: '50', kind: 'cv', generatedContent: '# CV', content: '# CV', updatedAt: 'now', generationRunId: '43' },
    ] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') return evaluation;
    if (command === 'retry_evaluation') return { ...evaluation, runs: [...evaluation.runs, { ...producer, id: '44', priorRunId: '42' }] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('40');
  await screen.findByDisplayValue('# CV');
  expect(screen.getByText('Evaluation · Run 41')).toBeTruthy();
  expect(screen.getByText('Accepted · report-model · structured-decision')).toBeTruthy();
  const generationCard = screen.getByRole('heading', { name: 'Run 43' }).closest('li')!;
  expect(within(generationCard).getByText('Document generation')).toBeTruthy();
  expect(within(generationCard).getByText('uses report from Run 41')).toBeTruthy();
  expect(within(generationCard).queryByRole('button', { name: /Retry/ })).toBeNull();
  expect(screen.getByRole('button', { name: 'Retry Run 42' })).toBeTruthy();
  expect(screen.getByText('Generated by OpenCode (Run 43).')).toBeTruthy();
  fireEvent.click(within(generationCard).getByText('Technical details'));
  expect(await within(generationCard).findByText('opencode')).toBeTruthy();
  expect(within(generationCard).getByText('unknown')).toBeTruthy();
  expect(within(generationCard).getByText('provider/document-model')).toBeTruthy();
  expect(within(generationCard).getByText(/downstream recipient was not observed/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', {
    evaluation_id: '40', prior_run_id: '42', timeout_ms: null, on_event: {},
  }));
  await screen.findByText('retries Run 42');
  expect(screen.getByText('Evaluation · Run 41')).toBeTruthy();
});

test.each([null, undefined])('unknown legacy report producer stays unknown independently of retry eligibility: %s', async reportRunId => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const failed = { id: '41', priorRunId: null, lifecycle: 'failed', model: 'unrelated-failed-model',
    promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  const evaluation = { id: '40', posting: 'Legacy posting', lifecycle: 'accepted', acceptedReport: report, reportRunId, createdAt: 'then', snapshots: [],
    runs: [failed, { ...failed, id: '42', purpose: 'document_generation', lifecycle: 'completed', model: 'document-model' }], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation' || command === 'retry_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('40');
  expect(await screen.findByText('Evaluation · Run —')).toBeTruthy();
  expect(screen.getByText('Accepted · — · —')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', {
    evaluation_id: '40', prior_run_id: '41', timeout_ms: null, on_event: {},
  }));
  expect(screen.getByText('Evaluation · Run —')).toBeTruthy();
});

test('upgraded history composes manual Provider selection, retry, Confirmations and current-draft exports', async () => {
  window.location.hash = '#/settings';
  persisted = { ...config, decisionProvider: 'clef-omni', decisionEndpoint: 'https://saved-recipient.example/v1/systemone?tenant=legacy' };
  const legacyRun: Run = { id: '41', priorRunId: null, lifecycle: 'completed', model: 'legacy-jev',
    promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  const legacyCorrection: Run = { ...legacyRun, id: '42', priorRunId: '41', model: 'jobfinder.local', effort: 'user-confirmation',
    diagnostics: [{ position: 0, kind: 'confirmations', content: Array.from(new TextEncoder().encode('[{"criterionIndex":0,"verdict":"partially_have"}]')), recordedAt: 'then' }] };
  const legacyReport: Report = { score: 25, recommendation: 'Weak match', criteria: [
    { title: 'Rust systems experience', weight: 50, status: 'partially_meets', rationale: 'Confirmed by you.', evidence: [],
      qualification: { verdict: 'partially_have', source: 'confirmed_by_you' } },
    { title: 'German B2', weight: 50, status: 'unknown', rationale: 'No evidence.', evidence: [] },
  ], strengths: [], gaps: [], uncertainty: ['German B2'], conflicts: [], actions: [], sources: [] };
  let currentReport = legacyReport;
  let reportRunId = '42';
  let runs = [legacyRun, legacyCorrection];
  let documents: GeneratedDocument[] = [{ id: '50', kind: 'cv', generatedContent: '# Legacy generated CV', content: '# Legacy saved edits', updatedAt: 'then' }];
  const evaluation = () => ({ id: '40', posting: 'Legacy Rust posting', lifecycle: 'accepted', acceptedReport: currentReport,
    reportRunId, createdAt: 'then', snapshots: [], runs, documents });
  const clipboard = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: clipboard } });
  const print = vi.spyOn(window, 'print').mockImplementation(() => {});
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { ...missing, status: 'ready', message: 'Settings saved.' }; }
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'list_remembered_qualifications') return [{ normalizedStatement: 'rust systems experience', verdict: 'partially_have', updatedAt: 'then' }];
    if (command === 'list_evaluations') return [{ id: '40', title: 'Legacy Rust posting', lifecycle: 'accepted', createdAt: 'then', score: currentReport.score, recommendation: currentReport.recommendation }];
    if (command === 'load_evaluation') return evaluation();
    if (command === 'retry_evaluation') {
      runs = [...runs, { ...legacyRun, id: '43', priorRunId: '42', purpose: 'evaluation', provider: 'local',
        endpoint: 'http://127.0.0.1:8080/v1/systemone?tenant=current', model: 'upgrade-current-model' }];
      return evaluation();
    }
    if (command === 'recalculate_evaluation') {
      reportRunId = '44';
      currentReport = { ...legacyReport, score: 75, recommendation: 'Good match', uncertainty: [], strengths: ['German B2'],
        criteria: [legacyReport.criteria[0], { ...legacyReport.criteria[1], status: 'meets', rationale: 'Confirmed by you.',
          qualification: { source: 'confirmed_by_you', verdict: 'have' } }] };
      runs = [...runs, { ...legacyCorrection, id: '44', priorRunId: '42', purpose: 'evaluation', provider: 'local', endpoint: 'local',
        diagnostics: [{ position: 0, kind: 'confirmations', content: Array.from(new TextEncoder().encode('[{"criterionIndex":1,"verdict":"have"}]')), recordedAt: 'now' }] }];
      return evaluation();
    }
    if (command === 'generate_documents') {
      const { request } = args as { request: { kinds: GeneratedDocument['kind'][]; replaceExisting: boolean } };
      if (request.kinds.includes('cv') && !request.replaceExisting) throw { code: 'document_exists' };
      const id = request.replaceExisting ? '46' : '45';
      runs = [...runs, { ...legacyRun, id, priorRunId: '44', purpose: 'document_generation', provider: 'opencode', endpoint: 'unknown', model: 'document-model' }];
      const generated = request.kinds.map((kind): GeneratedDocument => ({ id: kind === 'cv' ? '50' : '51', kind,
        content: `# ${kind} from Run ${id}`, generatedContent: `# ${kind} from Run ${id}`, generationRunId: id, updatedAt: 'now' }));
      documents = [...documents.filter(document => !request.kinds.includes(document.kind)), ...generated];
      return generated;
    }
    if (command === 'save_generated_document') {
      const { documentId, content } = args as { documentId: string; content: string };
      documents = documents.map(document => document.id === documentId ? { ...document, content } : document);
      return documents.find(document => document.id === documentId);
    }
    if (command === 'generate_documents_direct') return { documents: [{ kind: 'cv', content: '# Ephemeral tailored CV' }], explanation: null };
    throw new Error(`Unexpected command: ${command}`);
  });
  const view = render(<App />);
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(decisionCard, 'Decision engine');
  const providerSelect = within(screen.getByRole('dialog')).getByLabelText<HTMLSelectElement>('Evaluation provider');
  await waitFor(() => expect(providerSelect.value).toBe('clef-omni'));
  expect((screen.getByLabelText('Endpoint') as HTMLInputElement).value).toBe('https://saved-recipient.example/v1/systemone?tenant=legacy');
  fireEvent.change(providerSelect, { target: { value: 'local' } });
  fireEvent.change(screen.getByLabelText('Endpoint'), { target: { value: 'http://127.0.0.1:8080/v1/systemone?tenant=current' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await screen.findByText('Settings saved.');
  expect(persisted?.decisionProvider).toBe('local');
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  fireEvent.click(await screen.findByRole('button', { name: /Legacy Rust posting.*accepted/ }));
  await screen.findByDisplayValue('# Legacy saved edits');
  expect(screen.getByText('Evaluation · Run 42')).toBeTruthy();
  expect(screen.getByText('Generation Run unavailable for this older document.')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await screen.findByRole('heading', { name: 'Run 43' });
  expect(invoke).toHaveBeenCalledWith('retry_evaluation', { evaluation_id: '40', prior_run_id: '42', timeout_ms: null, on_event: {} });
  expect(screen.getByText('Evaluation · Run 42')).toBeTruthy();
  expect(screen.getByRole('img', { name: 'Match score: 25 out of 100' })).toBeTruthy();
  fireEvent.click(within(screen.getByRole('group', { name: 'Uncertainty: German B2' })).getByRole('button', { name: 'I have this' }));
  fireEvent.click(screen.getByRole('button', { name: 'Recalculate' }));
  await screen.findByText('Recalculated in Run 44. Your qualifications are remembered.');
  expect(invoke).toHaveBeenCalledWith('recalculate_evaluation', { evaluation_id: '40', prior_run_id: '42', confirmations: [{ criterionIndex: 1, verdict: 'have' }] });
  expect(screen.getByText('Evaluation · Run 44')).toBeTruthy();
  expect(within(screen.getByRole('heading', { name: 'Run 44' }).closest('li')!).getByText('recalculates Run 42')).toBeTruthy();
  expect(screen.getByRole('img', { name: 'Match score: 75 out of 100' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  await screen.findByDisplayValue('# cover_letter from Run 45');
  await screen.findByRole('heading', { name: 'Run 45' });
  expect(screen.getByDisplayValue('# Legacy saved edits')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Generate both' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Replace both' }));
  await screen.findByDisplayValue('# cv from Run 46');
  await screen.findByRole('heading', { name: 'Run 46' });
  expect(screen.getAllByText('Generated by OpenCode (Run 46).')).toHaveLength(2);
  for (const id of ['45', '46']) {
    const card = screen.getByRole('heading', { name: `Run ${id}` }).closest('li')!;
    expect(within(card).getByText('uses report from Run 44')).toBeTruthy();
    expect(within(card).queryByRole('button', { name: /Retry/ })).toBeNull();
  }
  expect(screen.getByText('Evaluation · Run 44')).toBeTruthy();
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Upgraded saved edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  await screen.findByText(/CV submitted edits saved/);
  expect(documents.find(document => document.kind === 'cv')).toMatchObject({ content: '# Upgraded saved edit', generatedContent: '# cv from Run 46', generationRunId: '46' });
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Newest unsaved export' } });
  fireEvent.click(screen.getByRole('button', { name: 'Copy CV' }));
  await waitFor(() => expect(clipboard).toHaveBeenCalledWith('# Newest unsaved export'));
  fireEvent.click(within(screen.getByLabelText('CV').closest('.generated-document')!).getByRole('button', { name: 'Print / Save as PDF' }));
  expect(print).toHaveBeenCalledTimes(1);
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Newest unsaved export');
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'A different direct posting' } });
  await clickGenerate('Generate tailored CV');
  await screen.findByDisplayValue('# Ephemeral tailored CV');
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Ephemeral tailored CV');
  expect(screen.queryByRole('button', { name: 'Save CV' })).toBeNull();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Legacy Rust posting' } });
  expect(screen.getByDisplayValue('# Newest unsaved export')).toBeTruthy();
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Newest unsaved export');
  expect(legacyReport.score).toBe(25);
  view.unmount();
  window.location.hash = '';
  render(<App />);
  await screen.findByRole('heading', startHeading);
  showDocuments();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'A different direct posting' } });
  expect(screen.queryByRole('button', { name: 'Open CV' })).toBeNull();
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(0);
});

test('saved generation and explicit replacement refresh activity while ordinary saves retain provenance', async () => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const producer = { id: '41', priorRunId: null as string | null, purpose: 'evaluation', lifecycle: 'completed', model: 'report-model',
    promptVersion: 'evaluation.jev.v5', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  let runs = [producer];
  let documents: { id: string; kind: string; content: string; generatedContent: string; generationRunId: string; updatedAt: string }[] = [];
  const evaluation = () => ({ id: '40', posting: 'Frozen posting', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs, documents });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') return evaluation();
    if (command === 'generate_documents') {
      const { request } = args as { request: { replaceExisting: boolean } };
      if (documents.length && !request.replaceExisting) throw { code: 'document_exists' };
      const id = String(41 + runs.length);
      runs = [...runs, { ...producer, id, priorRunId: '41', purpose: 'document_generation', model: 'document-model', effort: 'inherited',
        promptVersion: 'documents.v3', contractVersion: 'jobfinder.run.v1' }];
      documents = ['cv', 'cover_letter'].map((kind, index) => ({ id: String(50 + index), kind,
        content: `# ${kind} from Run ${id}`, generatedContent: `# ${kind} from Run ${id}`, generationRunId: id, updatedAt: 'now' }));
      return documents;
    }
    if (command === 'save_generated_document') {
      const { documentId, content } = args as { documentId: string; content: string };
      documents = documents.map(document => document.id === documentId ? { ...document, content } : document);
      return documents.find(document => document.id === documentId);
    }
    if (command === 'retry_evaluation') return { ...evaluation(), runs: [...runs, { ...producer, id: '44', priorRunId: '41' }] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('40');
  await clickGenerate('Generate both');
  await screen.findByDisplayValue('# cv from Run 42');
  await screen.findByRole('heading', { name: 'Run 42' });
  expect(screen.getAllByText('Generated by Run 42.')).toHaveLength(2);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# My saved edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  await screen.findByText(/CV submitted edits saved/);
  expect(screen.getAllByText('Generated by Run 42.')).toHaveLength(2);
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# My saved edit');
  fireEvent.click(screen.getByRole('button', { name: 'Generate both' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Replace both' }));
  await screen.findByDisplayValue('# cv from Run 43');
  await screen.findByRole('heading', { name: 'Run 43' });
  expect(screen.getByDisplayValue('# cover_letter from Run 43')).toBeTruthy();
  expect(screen.getAllByText('Generated by Run 43.')).toHaveLength(2);
  expect(screen.getByRole('heading', { name: 'Run 42' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Retry Run 43' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Retry Run 42' })).toBeNull();
  expect(screen.getByText('Evaluation · Run 41')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', {
    evaluation_id: '40', prior_run_id: '41', timeout_ms: null, on_event: {},
  }));
});

test.each([
  ['provider_error', 'failed', /The OpenCode provider failed/],
  ['cancelled', 'cancelled', /Document generation cancelled/],
  ['invalid', 'incomplete', /could not be validated/],
  ['conflict', 'failed', /reload an accepted Evaluation/],
  ['unavailable', 'failed', /Generation acceptance or history could not be confirmed/],
])('unsuccessful saved generation refreshes purpose-aware activity without replacing drafts: %s', async (code, lifecycle, notice) => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const producer = { id: '41', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', model: 'report-model',
    promptVersion: 'evaluation.jev.v5', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  const saved = { id: '50', kind: 'cv', content: '# Saved CV', generatedContent: '# Original CV', generationRunId: '42', updatedAt: 'now' };
  const evaluation = { id: '40', posting: 'Frozen posting', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [producer], documents: [saved] };
  let failed = false;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') return failed ? { ...evaluation, documents: [{ ...saved, content: '# Must not replace my draft' }],
      runs: [producer, { ...producer, id: '43', priorRunId: '41', purpose: 'document_generation', lifecycle }] } : evaluation;
    if (command === 'generate_documents') { failed = true; throw { code, message: 'PRIVATE provider response' }; }
    if (command === 'retry_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('40');
  await screen.findByDisplayValue('# Saved CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Keep my unsaved draft' } });
  await clickGenerate('Generate CV');
  await screen.findByText(notice);
  const card = (await screen.findByRole('heading', { name: 'Run 43' })).closest('li')!;
  expect(within(card).getByText('Document generation')).toBeTruthy();
  expect(within(card).getByText(lifecycle)).toBeTruthy();
  expect(within(card).queryByRole('button', { name: /Retry/ })).toBeNull();
  expect(screen.getByDisplayValue('# Keep my unsaved draft')).toBeTruthy();
  expect(screen.getByText('Generated by Run 42.')).toBeTruthy();
  expect(screen.getByText('Evaluation · Run 41')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Replace CV' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', {
    evaluation_id: '40', prior_run_id: '41', timeout_ms: null, on_event: {},
  }));
  expect(document.body.textContent).not.toContain('PRIVATE');
});

test.each(['same selection', 'new selection', 'refresh failure'])('unsuccessful generation activity refresh preserves recovery and context: %s', async outcome => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const producer = { id: '41', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', model: 'report-model',
    promptVersion: 'evaluation.jev.v5', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  const saved = { id: '50', kind: 'cv', content: '# Saved CV', generatedContent: '# Original CV', generationRunId: '42', updatedAt: 'now' };
  const evaluation = { id: '40', posting: 'Frozen posting', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [producer], documents: [saved] };
  let refreshing = false;
  let finish!: (value: unknown) => void;
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') {
      if ((args as { evaluation_id: string }).evaluation_id === 'other') return { ...evaluation, id: 'other', posting: 'Other posting',
        runs: [{ ...producer, id: '99' }], reportRunId: '99', documents: [{ ...saved, id: '90', content: '# Other CV' }] };
      if (refreshing) return new Promise((resolve, reject) => { finish = resolve; fail = reject; });
      return evaluation;
    }
    if (command === 'generate_documents') { refreshing = true; throw { code: 'cancelled', message: 'PRIVATE' }; }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('40');
  await screen.findByDisplayValue('# Saved CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Draft before cancellation' } });
  await clickGenerate('Generate CV');
  await screen.findByText(/Document generation cancelled/);
  expect((screen.getByRole('button', { name: 'Generate CV' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Newer draft during failure refresh' } });
  if (outcome === 'new selection') {
    await openEvaluationInMain('other');
    await screen.findByDisplayValue('# Other CV');
  }
  await act(async () => {
    if (outcome === 'refresh failure') fail(new Error('PRIVATE storage response'));
    else finish({ ...evaluation, documents: [{ ...saved, content: '# Must not replace draft' }],
      runs: [producer, { ...producer, id: '43', priorRunId: '41', purpose: 'document_generation', lifecycle: 'cancelled' }] });
  });
  if (outcome === 'new selection') {
    expect(screen.getByDisplayValue('# Other CV')).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Run 99' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Run 43' })).toBeNull();
    expect(screen.queryByText(/Document generation cancelled/)).toBeNull();
  } else {
    expect(screen.getByDisplayValue('# Newer draft during failure refresh')).toBeTruthy();
    expect(screen.getByText('Generated by Run 42.')).toBeTruthy();
    expect(screen.getByText(/Document generation cancelled/)).toBeTruthy();
    if (outcome === 'refresh failure') {
      expect(screen.getByText(/Activity could not be refreshed; reload local history to check whether the attempt was recorded/)).toBeTruthy();
    } else expect(screen.getByRole('heading', { name: 'Run 43' })).toBeTruthy();
  }
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Generate CV' }).disabled).toBe(false));
  expect(document.body.textContent).not.toContain('PRIVATE');
});

test.each(['same selection', 'new selection', 'refresh failure'])('post-generation activity refresh preserves drafts and context: %s', async outcome => {
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const run = { id: '41', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', model: 'report-model',
    promptVersion: 'evaluation.jev.v5', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  const generated = { id: '50', kind: 'cv', content: '# Generated CV', generatedContent: '# Generated CV', generationRunId: '43', updatedAt: 'now' };
  const evaluation = { id: '40', posting: 'Frozen posting', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now', snapshots: [], runs: [run], documents: [] };
  let refreshing = false;
  let finish!: (value: unknown) => void;
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') {
      if ((args as { evaluation_id: string }).evaluation_id === 'other') return { ...evaluation, id: 'other', posting: 'Other posting', runs: [{ ...run, id: '99' }], reportRunId: '99', documents: [{ ...generated, id: '90', content: '# Other CV', generationRunId: null }] };
      if (refreshing) return new Promise((resolve, reject) => { finish = resolve; fail = reject; });
      return evaluation;
    }
    if (command === 'generate_documents') { refreshing = true; return [generated]; }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('40');
  await clickGenerate('Generate CV');
  await screen.findByDisplayValue('# Generated CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Newer edit during activity refresh' } });
  if (outcome === 'new selection') {
    await openEvaluationInMain('other');
    await screen.findByDisplayValue('# Other CV');
  }
  await act(async () => {
    if (outcome === 'refresh failure') fail(new Error('PRIVATE refresh detail'));
    else finish({ ...evaluation, runs: [run, { ...run, id: '43', priorRunId: '41', purpose: 'document_generation' }], documents: [generated] });
  });
  if (outcome === 'new selection') {
    expect(screen.getByDisplayValue('# Other CV')).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Run 99' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Run 43' })).toBeNull();
    expect(screen.getByText('Generation Run unavailable for this older document.')).toBeTruthy();
  } else {
    expect(screen.getByDisplayValue('# Newer edit during activity refresh')).toBeTruthy();
    expect(screen.getByText('Generated by Run 43.')).toBeTruthy();
    if (outcome === 'refresh failure') {
      expect(screen.getByText('Generated Documents saved. Activity could not be refreshed; reload local history to inspect the generation Run.')).toBeTruthy();
      expect(document.body.textContent).not.toContain('PRIVATE');
      expect(screen.queryByRole('button', { name: 'Replace CV' })).toBeNull();
    } else expect(screen.getByRole('heading', { name: 'Run 43' })).toBeTruthy();
  }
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
  expect(await screen.findByRole('heading', startHeading)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Posting' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Cancel active Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('cancel_active_evaluation'));
  expect(screen.getByText('Cancelling the active Run...')).toBeTruthy();
});

test('does not report a failed save when only the subsequent checks fail', async () => {
  window.location.hash = '#/settings';
  render(<App />);
  await openSettingsDialog(setupTitle);
  fireEvent.change(screen.getByLabelText('General information repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  vi.mocked(invoke).mockResolvedValueOnce({ id: 'configuration', status: 'ready', message: 'Settings saved.' })
    .mockRejectedValueOnce(new Error('SECRET'))
    .mockResolvedValueOnce({ config, diagnostic: { ...missing, status: 'ready' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings were saved, but diagnostics could not complete. Open Setup checks and select Check again.');
  expect(document.body.textContent).not.toContain('SECRET');
});

test('history page lists Evaluations and loads the selected one in the app', async () => {
  const accepted = { id: '1', title: 'Accepted posting', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', score: 92, recommendation: 'Strong match' };
  const incomplete = { id: '2', title: 'Incomplete posting', lifecycle: 'incomplete', createdAt: '2026-09-08T12:00:00Z', score: null, recommendation: null };
  const cancelled = { id: '3', title: 'Cancelled posting', lifecycle: 'cancelled', createdAt: '2026-09-07T12:00:00Z', score: null, recommendation: null };
  const failed = { id: '4', title: 'Failed posting', lifecycle: 'failed', createdAt: '2026-09-06T12:00:00Z', score: null, recommendation: null };
  const active = { id: '5', title: 'Active posting', lifecycle: 'submitted', createdAt: '2026-09-05T12:00:00Z', score: null, recommendation: null };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'list_evaluations') return [accepted, incomplete, cancelled, failed, active];
    if (command === 'load_evaluation') return { ...accepted, posting: accepted.title, acceptedReport: null, snapshots: [], runs: [], documents: [] };
    throw new Error('Unexpected command');
  });
  window.location.hash = '#/history';
  render(<App />);
  expect(await screen.findByRole('heading', { name: 'Evaluation history' })).toBeTruthy();
  for (const lifecycle of ['accepted', 'incomplete', 'cancelled', 'failed', 'submitted']) {
    expect(screen.getByText(lifecycle, { exact: true })).toBeTruthy();
  }
  fireEvent.click(screen.getByRole('button', { name: /^accepted posting/i }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('load_evaluation', { evaluation_id: '1' }));
  expect(screen.getByRole('heading', startHeading)).toBeTruthy();
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe(accepted.title);
  expect(screen.queryByRole('heading', { name: 'Evaluation history' })).toBeNull();
});

test('history searches stored posting text, refreshes the active query, resets, and confirms clearing even with no matches', async () => {
  window.location.hash = '#/history';
  let entries = [{ id: '1', title: 'Older engineer role', lifecycle: 'failed', createdAt: '2026-09-09T12:00:00Z', score: null, recommendation: null }];
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_evaluations') {
      const search = (args as { search?: string } | undefined)?.search;
      return !search || search === 'RUST' ? entries : [];
    }
    if (command === 'clear_evaluations') { entries = []; return; }
    throw new Error('Unexpected command');
  });
  const view = render(<App />);
  await screen.findByText('Older engineer role');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Refresh' }) as HTMLButtonElement).disabled).toBe(false));
  const search = screen.getByRole('searchbox', { name: 'Search past job postings' });
  fireEvent.change(search, { target: { value: '  RUST  ' } });
  fireEvent.click(screen.getByRole('button', { name: 'Search' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('list_evaluations', { search: 'RUST' }));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Refresh' }) as HTMLButtonElement).disabled).toBe(false));
  expect(screen.getByText('Older engineer role')).toBeTruthy();
  const searches = vi.mocked(invoke).mock.calls.filter(([command, args]) => command === 'list_evaluations' && args).length;
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(vi.mocked(invoke).mock.calls.filter(([command, args]) => command === 'list_evaluations' && args)).toHaveLength(searches + 1));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Reset' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole('button', { name: 'Reset' }));
  expect((search as HTMLInputElement).value).toBe('');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Search' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.change(search, { target: { value: 'unmatched' } });
  fireEvent.click(screen.getByRole('button', { name: 'Search' }));
  await screen.findByText('No saved job postings match your search.');
  fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
  expect(screen.getByRole('alert').textContent).toContain('even those hidden by this search');
  expect(invoke).not.toHaveBeenCalledWith('clear_evaluations');
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByRole('alert')).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith('clear_evaluations');
  fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
  fireEvent.click(screen.getByRole('button', { name: 'Confirm clear all' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('clear_evaluations'));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Reset' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole('button', { name: 'Reset' }));
  await screen.findByText('No Evaluations saved yet. Go back to start a new brief.');
  view.unmount();
  render(<App />);
  await screen.findByText('No Evaluations saved yet. Go back to start a new brief.');
});

test.each(['meets', 'partially_meets'])('shows original Have sources for a %s compound resolution and opens each saved entry', async status => {
  const title = 'Experience with Python and AWS';
  const support = [{ statement: 'aws experience', verdict: 'have' }, { statement: 'python experience', verdict: 'have' }];
  const evaluation = { id: '27', posting: title, lifecycle: 'accepted', createdAt: 'now', snapshots: [], runs: [], documents: [],
    acceptedReport: { score: status === 'meets' ? 100 : 50, recommendation: 'Match', criteria: [{ title, weight: 100, status,
      rationale: 'Verified components.', evidence: [], qualification: { source: 'remembered', verdict: status === 'meets' ? 'have' : 'partially_have',
        statement: support[0].statement, matchKind: 'semantic', supportingQualifications: support } }], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] } };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    if (command === 'list_remembered_qualifications') return support.map(q => ({ normalizedStatement: q.statement, verdict: q.verdict, updatedAt: '2026-10-02' }));
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain('27');
  const row = await openEvidence(title);
  expect(within(row).getByText(/original saved verdicts have not changed/)).toBeTruthy();
  expect(within(row).getAllByText('Have', { exact: true })).toHaveLength(2);
  expect(within(row).queryByText('Partially have', { exact: true })).toBeNull();
  fireEvent.click(within(row).getByRole('button', { name: /python experience/ }));
  const panel = within(await screen.findByRole('region', { name: 'Remembered Qualifications' }));
  await panel.findByText('python experience');
  expect((panel.getByRole('searchbox') as HTMLInputElement).value).toBe('python experience');
});

test.each(['single', 'all', 'already deleted'])('deleting %s history reconciles the selected report and surviving entries', async kind => {
  const selected = { id: '1', posting: 'Rust engineer', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', snapshots: [], runs: [], documents: [],
    acceptedReport: { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] } };
  let entries = [
    { id: '1', title: selected.posting, lifecycle: 'accepted', createdAt: selected.createdAt, score: 92, recommendation: 'Strong match' },
    { id: '2', title: 'Other posting', lifecycle: 'failed', createdAt: selected.createdAt, score: null, recommendation: null },
  ];
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation') return selected;
    if (command === 'list_evaluations') return entries;
    if (command === 'delete_evaluation') {
      entries = entries.filter(item => item.id !== (args as { evaluationId: string }).evaluationId);
      if (kind === 'already deleted') throw { code: 'not_found' };
      return;
    }
    if (command === 'clear_evaluations') { entries = []; return; }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local History' });
  await openEvaluationInMain('1');
  await screen.findByLabelText('Accepted report');
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText('Rust engineer');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Clear all' }) as HTMLButtonElement).disabled).toBe(false));
  if (kind !== 'all') {
    fireEvent.click(screen.getByRole('button', { name: 'Delete posting: Rust engineer' }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('delete_evaluation', { evaluationId: '1' }));
    await waitFor(() => expect(screen.queryByText('Rust engineer')).toBeNull());
    expect(screen.getByText('Other posting')).toBeTruthy();
  } else {
    fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    fireEvent.click(screen.getByRole('button', { name: 'Confirm clear all' }));
    await screen.findByText('No Evaluations saved yet. Go back to start a new brief.');
  }
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.queryByLabelText('Accepted report')).toBeNull();
  expect(screen.getByText(/The selected Evaluation was deleted/)).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
});

test.each(['single', 'all'])('pending %s deletion blocks conflicting work across navigation and refreshes remounted history', async kind => {
  let finish!: () => void;
  const report = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const loaded = (id: string) => ({ id, posting: id === '1' ? 'First posting' : 'Second posting', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', snapshots: [], runs: [], documents: [], acceptedReport: report });
  let entries = ['1', '2'].map(id => ({ ...loaded(id), title: loaded(id).posting, score: 92, recommendation: 'Strong match' }));
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation') return loaded((args as { evaluation_id: string }).evaluation_id);
    if (command === 'list_evaluations') return entries;
    if (command === 'delete_evaluation' || command === 'clear_evaluations') {
      await new Promise<void>(resolve => { finish = resolve; });
      entries = kind === 'all' ? [] : entries.filter(item => item.id !== '1'); return;
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local History' });
  await openEvaluationInMain('1');
  await screen.findByLabelText('Accepted report');
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText('First posting');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Delete posting: First posting' }) as HTMLButtonElement).disabled).toBe(false));
  if (kind === 'single') fireEvent.click(screen.getByRole('button', { name: 'Delete posting: First posting' }));
  else {
    fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    fireEvent.click(screen.getByRole('button', { name: 'Confirm clear all' }));
  }
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  const second = await screen.findByRole('button', { name: /^Second posting/ });
  expect((second as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Delete posting: First posting' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  await openEvaluationInMain('2');
  expect(invoke).not.toHaveBeenCalledWith('load_evaluation', { evaluation_id: '2' });
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText('First posting');
  await act(async () => finish());
  await waitFor(() => expect(screen.queryByText('First posting')).toBeNull());
  if (kind === 'all') {
    await screen.findByText('No Evaluations saved yet. Go back to start a new brief.');
    fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
    expect(screen.queryByLabelText('Accepted report')).toBeNull();
    expect(screen.getByText(/The selected Evaluation was deleted/)).toBeTruthy();
    return;
  }
  const remaining = screen.getByRole('button', { name: /^Second posting/ });
  await waitFor(() => expect((remaining as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(remaining);
  await screen.findByLabelText('Accepted report');
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('Second posting');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false));
  expect(screen.getByLabelText('Accepted report')).toBeTruthy();
  expect(screen.queryByText(/The selected Evaluation was deleted/)).toBeNull();
});

test.each(['single', 'all'])('failed %s history deletion keeps entries and allows retry without exposing backend errors', async kind => {
  window.location.hash = '#/history';
  let fail = true;
  let finish!: () => void;
  let entries = [{ id: '1', title: 'Stored posting', lifecycle: 'failed', createdAt: '2026-09-09T12:00:00Z', score: null, recommendation: null }];
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_evaluations') return entries;
    if (command === 'delete_evaluation' || command === 'clear_evaluations') {
      await new Promise<void>(resolve => { finish = resolve; });
      if (fail) throw new Error('SECRET');
      entries = []; return;
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByText('Stored posting');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Clear all' }) as HTMLButtonElement).disabled).toBe(false));
  const remove = () => {
    if (kind === 'single') fireEvent.click(screen.getByRole('button', { name: 'Delete posting: Stored posting' }));
    else {
      fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
      fireEvent.click(screen.getByRole('button', { name: 'Confirm clear all' }));
    }
  };
  remove();
  for (const name of ['Refresh', 'Reset', 'Clear all', 'Delete posting: Stored posting']) {
    expect((screen.getByRole('button', { name }) as HTMLButtonElement).disabled).toBe(true);
  }
  await act(async () => finish());
  await screen.findByText('History could not be deleted. Check PostgreSQL and try again.');
  expect(screen.getByText('Stored posting')).toBeTruthy();
  expect(document.body.textContent).not.toContain('SECRET');
  fail = false;
  remove();
  await act(async () => finish());
  await screen.findByText('No Evaluations saved yet. Go back to start a new brief.');
});

test('main window loads the Evaluation requested from the history window', async () => {
  const acceptedReport = { score: 92, recommendation: 'Strong match', criteria: [{ title: 'Evidence', weight: 100, status: 'meets', rationale: 'Accepted evidence.', evidence: [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt: 'Accepted excerpt.', url: null }] }], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const acceptedLoaded = { id: '1', title: 'Accepted posting', posting: 'Accepted posting', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', acceptedReport, snapshots: [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }], runs: [{ id: '1', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'accepted-model', effort: 'low' }], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'load_evaluation') return acceptedLoaded;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('1');
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('load_evaluation', { evaluation_id: '1' }));
  expect(screen.getByLabelText('Accepted report')).toBeTruthy();
  await openEvidence('Evidence');
  expect(screen.getAllByText('Accepted excerpt.').length).toBe(2);
  expect(screen.queryByLabelText('Selected Evaluation')).toBeNull();
  expect(screen.getByLabelText('Evaluation source snapshots').textContent).toContain('cv.md - 2 bytes');
});

test.each([
  ['Settings', 'Settings'],
  ['Local History', 'Evaluation history'],
])('%s opens an in-app page and Back preserves the posting', async (page, heading) => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_evaluations' || command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local History' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Unsaved posting' } });
  fireEvent.click(screen.getByRole('button', { name: page }));
  expect(await screen.findByRole('heading', { name: heading })).toBeTruthy();
  expect(screen.queryByRole('heading', startHeading)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.getByRole('heading', startHeading)).toBeTruthy();
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('Unsaved posting');
  expect(screen.queryByRole('button', { name: /V1|V2/ })).toBeNull();
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'open_history_window' || command === 'open_settings_window')).toBe(false);
});

test('main window shows the application start page without the settings sections', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  expect(screen.queryByRole('heading', { name: 'Settings' })).toBeNull();
  expect(screen.queryByRole('heading', { name: 'Saved source boundary' })).toBeNull();
  expect(screen.queryByRole('heading', { name: checksTitle })).toBeNull();
});

test('switches between Evaluate and Documents without moving or losing the posting', async () => {
  persisted = config;
  render(<App />);
  await screen.findByRole('heading', startHeading);
  const evaluate = screen.getByRole('tab', { name: 'Evaluate', selected: true });
  const posting = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Job posting' });
  fireEvent.change(posting, { target: { value: 'Rust systems engineer' } });
  expect(screen.getByRole('button', { name: 'Start Evaluation' })).toBeTruthy();
  expect(screen.queryByRole('region', { name: 'Tailored documents' })).toBeNull();

  showDocuments();
  const documents = screen.getByRole('tab', { name: 'Documents', selected: true });
  expect(screen.queryByRole('button', { name: 'Start Evaluation' })).toBeNull();
  expect(screen.getByRole('region', { name: 'Tailored documents' })).toBeTruthy();
  expect(screen.getByRole('textbox', { name: 'Job posting' })).toBe(posting);
  expect(posting.value).toBe('Rust systems engineer');
  fireEvent.change(posting, { target: { value: 'Frontend engineer' } });

  fireEvent.keyDown(documents, { key: 'ArrowLeft' });
  expect(screen.getByRole('tab', { name: 'Evaluate', selected: true })).toBe(evaluate);
  expect(document.activeElement).toBe(evaluate);
  expect(screen.getByRole('button', { name: 'Start Evaluation' })).toBeTruthy();
  expect(screen.queryByRole('region', { name: 'Tailored documents' })).toBeNull();
  expect(screen.getByRole('textbox', { name: 'Job posting' })).toBe(posting);
  expect(posting.value).toBe('Frontend engineer');
  expect(vi.mocked(invoke).mock.calls.filter(([command]) =>
    command === 'start_evaluation' || command === 'generate_documents_direct')).toEqual([]);
});

test.each(['Settings', 'Local History'])('%s keeps an active Run alive and Back restores cancellation and its result', async page => {
  let finish!: (value: unknown) => void;
  const result = { id: '1', posting: 'Active posting', lifecycle: 'cancelled', acceptedReport: null,
    createdAt: 'now', snapshots: [], runs: [], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'list_remembered_qualifications') return [];
    if (command === 'list_evaluations') return [{ id: '2', title: 'Older posting', lifecycle: 'failed', createdAt: 'now', score: null, recommendation: null }];
    if (command === 'start_evaluation') return new Promise(resolve => { finish = resolve; });
    if (command === 'cancel_active_evaluation') return undefined;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local History' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: result.posting } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  fireEvent.click(screen.getByRole('button', { name: page }));
  if (page === 'Settings') await openSettingsDialog(careerCard, 'Career materials');
  const blocked = await screen.findByRole('button', { name: page === 'Settings' ? 'Save changes' : /^Older posting/ });
  expect((blocked as HTMLButtonElement).disabled).toBe(true);
  if (page === 'Local History') {
    for (const name of ['Clear all', 'Delete posting: Older posting']) expect((screen.getByRole('button', { name }) as HTMLButtonElement).disabled).toBe(true);
  }
  expect(screen.getByText(/An operation is still running/)).toBeTruthy();
  if (page === 'Settings') closeSettingsDialog('Cancel');
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  fireEvent.click(screen.getByRole('button', { name: 'Cancel active Run' }));
  expect(invoke).toHaveBeenCalledWith('cancel_active_evaluation');
  fireEvent.click(screen.getByRole('button', { name: page }));
  await act(async () => finish(result));
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.getByText('Run cancelled. No report was accepted; review the Run lifecycle.')).toBeTruthy();
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe(result.posting);
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'start_evaluation')).toHaveLength(1);
});

test('history errors can be refreshed and Back works while page data is still loading', async () => {
  let fail = true;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return new Promise(() => {});
    if (command === 'list_remembered_qualifications') return [];
    if (command === 'list_evaluations') {
      if (fail) throw new Error('SECRET');
      return [];
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local History' });
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('run_diagnostics'));
  const dialog = await openSettingsDialog(careerCard, 'Career materials');
  expect(within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Save changes' }).disabled).toBe(true);
  closeSettingsDialog('Cancel');
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText('Local history is unavailable. Check PostgreSQL and refresh.');
  expect(document.body.textContent).not.toContain('SECRET');
  fail = false;
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await screen.findByText('No Evaluations saved yet. Go back to start a new brief.');
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.getByRole('heading', startHeading)).toBeTruthy();
});

test('saving in-app settings updates the Evaluation source boundary without an event bridge', async () => {
  persisted = config;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local History' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Draft posting' } });
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
  await screen.findByText(/Saved settings loaded/);
  await openSettingsDialog(careerCard, 'Career materials');
  const newPath = 'C:\\disposable\\new-cv.md';
  fireEvent.change(screen.getByLabelText('English CV'), { target: { value: newPath } });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await screen.findByText('Settings saved.');
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('Draft posting');
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('start_evaluation', expect.objectContaining({ paths: [newPath] })));
});

test.each(['missing', 'ready'])('OpenCode %s gates fresh documents without blocking Evaluation acceptance', async opencode => {
  const report = { score: 100, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const evaluation = { id: '40', posting: 'Rust engineer', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [{ id: '41', lifecycle: 'completed', model: 'fake-jev', effort: 'structured-decision' }], documents: [] };
  const documents = [
    { id: '42', kind: 'cv', generatedContent: '# Generated CV', content: '# Generated CV', updatedAt: 'now' },
    { id: '43', kind: 'cover_letter', generatedContent: '# Generated letter', content: '# Generated letter', updatedAt: 'now' },
  ];
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: { ...config, documentGenerator: 'opencode' }, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'opencode' ? opencode : 'ready' }));
    if (command === 'start_evaluation') return evaluation;
    if (command === 'generate_documents') return documents;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: opencode === 'ready' ? 'History on • OpenCode connected' : 'History on • Connect OpenCode' });
  expect(screen.queryByRole('button', { name: 'Generate both' })).toBeNull();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Evaluation accepted. Report accepted with score 100/100.');
  expect(invoke).toHaveBeenCalledWith('start_evaluation', {
    posting: evaluation.posting, paths: config.careerMaterialPaths, timeout_ms: null, on_event: {},
  });
  expect(screen.queryByLabelText('CV')).toBeNull();
  expect(screen.queryByLabelText('cover letter')).toBeNull();
  for (const label of ['Generate CV', 'Generate cover letter', 'Generate both']) {
    const button = screen.getByRole('button', { name: label }) as HTMLButtonElement;
    expect(button.disabled).toBe(opencode === 'missing');
    expect(button.title).toBe(opencode === 'missing' ? 'Connect OpenCode to generate documents' : '');
    if (opencode === 'missing') fireEvent.click(button);
  }
  if (opencode === 'missing') {
    expect(invoke).not.toHaveBeenCalledWith('generate_documents', expect.anything());
    expect(screen.queryByLabelText('CV')).toBeNull();
    expect(screen.queryByLabelText('cover letter')).toBeNull();
  } else {
    fireEvent.click(screen.getByRole('button', { name: 'Generate both' }));
    await screen.findByDisplayValue('# Generated CV');
    expect(screen.getByDisplayValue('# Generated letter')).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: evaluation.id, kinds: ['cv', 'cover_letter'], replaceExisting: false, generator: 'opencode' } });
  }
  expect(within(screen.getByRole('main', { name: 'Accepted report' })).getByText('Strong match')).toBeTruthy();
  expect(screen.getByText('Evaluation · Run 41')).toBeTruthy();
  expect(screen.getByText('Accepted · fake-jev · structured-decision')).toBeTruthy();
});

test.each(['missing', 'ready'])('with the default configuration OpenCode %s does not gate fresh documents', async opencode => {
  const report = { score: 100, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const evaluation = { id: '40', posting: 'Rust engineer', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [{ id: '41', lifecycle: 'completed', model: 'fake-jev', effort: 'structured-decision' }], documents: [] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'opencode' ? opencode : 'ready' }));
    if (command === 'start_evaluation') return evaluation;
    if (command === 'generate_documents') return [{ id: '42', kind: 'cv', generatedContent: '# Built-in CV', content: '# Built-in CV', updatedAt: 'now' }];
    throw new Error('Unexpected command');
  });
  expect(config.documentGenerator).toBeUndefined();
  render(<App />);
  await screen.findByRole('button', { name: opencode === 'ready' ? 'History on • OpenCode connected' : 'History on • Connect OpenCode' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Evaluation accepted. Report accepted with score 100/100.');
  await screen.findByText('Detected from the posting.');
  for (const label of ['Generate CV', 'Generate cover letter', 'Generate both']) {
    const button = screen.getByRole('button', { name: label }) as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    expect(button.title).toBe('');
  }
  fireEvent.click(screen.getByRole('button', { name: 'Generate CV' }));
  await screen.findByDisplayValue('# Built-in CV');
});

test('the built-in generator saves documents while OpenCode is missing and labels its on-device Run', async () => {
  const report = { score: 100, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const producer: Run = { id: '41', priorRunId: null, purpose: 'evaluation', lifecycle: 'completed', model: 'fake-jev',
    promptVersion: 'evaluation.jev.v5', contractVersion: 'jobfinder.jev.v1', effort: 'structured-decision' };
  let runs: Run[] = [producer];
  let documents: GeneratedDocument[] = [];
  const evaluation = () => ({ id: '40', posting: 'Rust engineer', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs, documents });
  const explanation = { version: 1, generator: 'algorithm', company: null, coverLetter: null, truncated: false,
    cv: { requirements: [{ title: 'Rust', weight: 10, status: 'meets', eligible: true, evidence: [{ job: null, text: 'Built Rust services.' }] }] } };
  persisted = { ...config, documentGenerator: 'algorithm' };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: persisted, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'opencode' ? 'missing' : 'ready' }));
    if (command === 'start_evaluation' || command === 'load_evaluation') return evaluation();
    if (command === 'generate_documents') {
      runs = [...runs, { ...producer, id: '42', priorRunId: '41', purpose: 'document_generation', provider: 'local', endpoint: 'local',
        model: 'jobfinder.algorithm', effort: 'deterministic', promptVersion: 'documents.algorithm.v1', contractVersion: 'jobfinder.run.v1',
        diagnostics: [{ position: 0, kind: 'document_explanation', content: Array.from(new TextEncoder().encode(JSON.stringify(explanation))), recordedAt: 'now' }] }];
      documents = [{ id: '50', kind: 'cv', content: '# Built-in CV', generatedContent: '# Built-in CV', generationRunId: '42', updatedAt: 'now' }];
      return documents;
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'History on • Connect OpenCode' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust engineer' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Evaluation accepted. Report accepted with score 100/100.');
  expect(screen.getByText(/^Documents are composed on this device from your Primary CV\. Generate from/)).toBeTruthy();
  expect(screen.queryByText(/OpenCode is required only for documents/)).toBeNull();
  await screen.findByText('Detected from the posting.');
  for (const label of ['Generate CV', 'Generate cover letter', 'Generate both']) {
    const button = screen.getByRole('button', { name: label }) as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    expect(button.title).toBe('');
  }
  expect(screen.queryByText(/Connect OpenCode to generate documents/)).toBeNull();
  await clickGenerate('Generate CV');
  await screen.findByDisplayValue('# Built-in CV');
  expect(invoke).toHaveBeenCalledWith('generate_documents', { request: { evaluationId: '40', kinds: ['cv'], replaceExisting: false, generator: 'algorithm' } });
  await screen.findByText('Generated by the built-in generator (Run 42).');
  const card = (await screen.findByRole('heading', { name: 'Run 42' })).closest('li')!;
  fireEvent.click(within(card).getByText('Technical details'));
  expect(await within(card).findByText('Generated on this device by the built-in algorithm; no career text left the machine.')).toBeTruthy();
  expect(within(card).queryByText(/OpenCode uses its own provider configuration/)).toBeNull();
  expect(within(card).getByText('jobfinder.algorithm')).toBeTruthy();
  // The explanation is not repeated as a raw diagnostic.
  expect(within(card).queryByLabelText('document_explanation diagnostic')).toBeNull();
  expect(within(card).queryByText(/Built Rust services/)).toBeNull();
});

test('the built-in generator tailors drafts while OpenCode is missing and shows its fixed errors', async () => {
  const notEnglish = 'The Primary CV does not look English. Add an English Primary CV in Settings. jobFinder does not translate documents.';
  let failure: { code: string; message: string } | null = null;
  persisted = { ...config, documentGenerator: 'algorithm' };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: persisted, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'opencode' ? 'missing' : 'ready' }));
    if (command === 'generate_documents_direct') {
      if (failure) throw failure;
      return { documents: [{ kind: 'cv', content: '# Tailored built-in CV' }], explanation: null };
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'History on • Connect OpenCode' });
  showDocuments();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Requirements:\nRust' } });
  chooseOutput('cv');
  const tailor = screen.getByRole<HTMLButtonElement>('button', { name: directGenerate });
  await waitFor(() => expect(tailor.disabled).toBe(false));
  expect(screen.queryByText(/Connect OpenCode to tailor documents/)).toBeNull();
  fireEvent.click(tailor);
  const editor = await openTailoredDraft('cv');
  expect(editor.value).toBe('# Tailored built-in CV');
  expect(invoke).toHaveBeenCalledWith('generate_documents_direct', { request: { posting: 'Requirements:\nRust', paths: config.careerMaterialPaths, kinds: ['cv'], generator: 'algorithm' } });
  fireEvent.change(editor, { target: { value: '# Keep this edit' } });
  closeTailoredDraft();
  const replace = 'Replace selected';
  failure = { code: 'primary_cv_not_english', message: notEnglish };
  await clickGenerate(replace);
  expect((await screen.findByText(notEnglish)).getAttribute('role')).toBe('status');
  failure = { code: 'unknown', message: 'SECRET' };
  await clickGenerate(replace);
  await screen.findByText('Tailored documents could not be generated. The built-in generator could not produce the document. Check the Primary CV in Settings, then retry. Existing content and drafts are preserved.');
  expect((await openTailoredDraft('cv')).value).toBe('# Keep this edit');
  expect(document.body.textContent).not.toContain('SECRET');
  expect(document.body.textContent).not.toContain('OpenCode readiness');
});

test('keeps saved authoring drafts with their Evaluation across navigation and active work', async () => {
  const acceptedReport = { score: 92, recommendation: 'Strong match', criteria: [{ title: 'Evidence', weight: 100, status: 'meets', rationale: 'Accepted evidence.', evidence: [{ kind: 'local', source: config.careerMaterialPaths[0], excerpt: 'Accepted excerpt.', url: null }] }], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const first = { id: '1', title: 'First posting', lifecycle: 'accepted', createdAt: '2026-09-09T12:00:00Z', score: 92, recommendation: 'Strong match' };
  const second = { id: '2', title: 'Second posting', lifecycle: 'accepted', createdAt: '2026-09-08T12:00:00Z', score: 92, recommendation: 'Strong match' };
  const firstDocument = { id: '11', kind: 'cv', generatedContent: '# Generated CV', content: '# Edited CV', updatedAt: 'now' };
  const secondDocument = { id: '22', kind: 'cover_letter', generatedContent: '# Generated letter', content: '# Generated letter', updatedAt: 'now' };
  const run = { id: '1', lifecycle: 'completed', promptVersion: 'evaluation.v1', contractVersion: 'jobfinder.run.v1', model: 'fake-model', effort: 'low' };
  const loaded = (item: typeof first, documents: typeof firstDocument[]) => ({ ...item, posting: item.title, acceptedReport, snapshots: [], runs: [run], documents });
  let rejectFirstGeneration: (error: unknown) => void = () => {};
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'list_evaluations') return [first, second];
    if (command === 'load_evaluation') return (args as { evaluation_id: string }).evaluation_id === '1'
      ? loaded(first, [firstDocument]) : loaded(second, [secondDocument]);
    if (command === 'generate_documents') return new Promise((_, reject) => { rejectFirstGeneration = reject; });
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('1');
  expect(await screen.findByDisplayValue('# Edited CV')).toBeTruthy();
  expect(within(screen.getByRole('region', { name: 'CV page preview' })).getByRole('heading', { name: 'Edited CV' })).toBeTruthy();
  expect(screen.queryByDisplayValue('# Generated letter')).toBeNull();
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Local edit' } });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'New posting' } });
  expect(screen.queryByLabelText('CV')).toBeNull();
  expect(screen.getByRole('button', { name: 'Generate tailored CV' })).toBeTruthy();
  for (const page of ['Settings', 'Local History']) {
    fireEvent.click(screen.getByRole('button', { name: page }));
    fireEvent.click(await screen.findByRole('button', { name: 'Back to Evaluation' }));
    expect(screen.queryByLabelText('CV')).toBeNull();
    expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('New posting');
    expect(screen.getByRole('main', { name: 'Accepted report' })).toBeTruthy();
  }
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: first.title } });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Local edit');
  await clickGenerate('Generate cover letter');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(true));
  expect((screen.getByRole('button', { name: 'Retry latest Run' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole('button', { name: 'Cancel generation' })).toBeTruthy();
  await openEvaluationInMain('2');
  expect(screen.queryByLabelText('Selected Evaluation')).toBeNull();
  await act(async () => rejectFirstGeneration({ code: 'cancelled' }));
  await openEvaluationInMain('2');
  expect(await screen.findByDisplayValue('# Generated letter')).toBeTruthy();
  expect(screen.queryByLabelText('CV')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Replace cover letter' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Print / Save as PDF' })).toBeTruthy();
  expect(screen.getByRole('region', { name: 'cover letter page preview' }).textContent).toContain('Generated letter');
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Generated letter');
  expect(screen.queryByText(/Document generation cancelled/)).toBeNull();
  await openEvaluationInMain('1');
  expect(await screen.findByDisplayValue('# Local edit')).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(false);
});

test.each(['success', 'failure'])('pending save %s preserves newer edits across cross-window Evaluation selection', async outcome => {
  const acceptedReport = { score: 92, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  let firstDocument = { id: '11', kind: 'cv', content: '# First CV', generatedContent: '# First CV', updatedAt: 'now' };
  const secondDocument = { ...firstDocument, id: '22', content: '# Second CV', generatedContent: '# Second CV' };
  let finish!: (document: typeof firstDocument) => void;
  let fail!: (error: unknown) => void;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'load_evaluation') {
      const id = (args as { evaluation_id: string }).evaluation_id;
      return { id, posting: id === '1' ? 'First posting' : 'Second posting', lifecycle: 'accepted', acceptedReport, createdAt: 'now', snapshots: [], runs: [], documents: [id === '1' ? firstDocument : secondDocument] };
    }
    if (command === 'save_generated_document') return new Promise((resolve, reject) => { finish = resolve; fail = reject; });
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('1');
  await screen.findByDisplayValue('# First CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Submitted first edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save CV' }));
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Newer first edit' } });
  await openEvaluationInMain('2');
  await screen.findByDisplayValue('# Second CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Unsaved second edit' } });
  await act(async () => {
    if (outcome === 'success') {
      firstDocument = { ...firstDocument, content: '# Submitted first edit' };
      finish(firstDocument);
    } else fail(new Error('SECRET'));
  });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Unsaved second edit');
  expect(screen.queryByText(/submitted edits saved|edits could not be saved/)).toBeNull();
  await openEvaluationInMain('1');
  await screen.findByDisplayValue('# Newer first edit');
  expect((screen.getByRole('button', { name: 'Save CV' }) as HTMLButtonElement).disabled).toBe(false);
  expect(screen.getByRole('region', { name: 'CV page preview' }).textContent).toContain('Newer first edit');
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  await openEvaluationInMain('2');
  await screen.findByDisplayValue('# Unsaved second edit');
  expect(document.body.textContent).not.toContain('SECRET');
});

test.each([
  [false, false, 'Local session only — history off • Connect Postgres / OpenCode'],
  [false, true, 'Local session only — history off • Connect Postgres'],
  [true, false, 'History on • Connect OpenCode'],
  [true, true, 'History on • OpenCode connected'],
])('shows add-on status across Evaluation, history and setup (%s / %s)', async (postgres, opencode, label) => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check,
      status: check.id === 'opencode' ? opencode ? 'ready' : 'missing'
        : ['postgres', 'migrations'].includes(check.id) ? postgres ? 'ready' : 'missing' : check.status,
    }));
    if (command === 'list_evaluations' || command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: label });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust required' } });
  expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: label }));
  await screen.findByRole('dialog', { name: checksTitle });
  expect(screen.getByText('Postgres and OpenCode are optional add-ons. Evaluate now; connect Postgres for history and saved documents. OpenCode is needed for freely written documents and Apply feedback. Session work is discarded on restart.', { exact: false })).toBeTruthy();
  await waitFor(() => expect((screen.getByRole('button', { name: 'Check again' }) as HTMLButtonElement).disabled).toBe(false));
  closeSettingsDialog();
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.getByRole('button', { name: label })).toBeTruthy();
  expect(screen.getByDisplayValue('Rust required')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText(/No Evaluations saved yet/);
  expect(screen.getByRole('button', { name: label })).toBeTruthy();
  expect(screen.queryByText(/Local history is unavailable/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: label }));
  await screen.findByRole('dialog', { name: checksTitle });
  closeSettingsDialog();
  await openSettingsDialog(/^Local storage /, 'Local storage');
  expect(screen.getByText(/Connecting Postgres starts history with future Evaluations/)).toBeTruthy();
});

test('keeps history off until migrations are ready and refreshes add-on status after setup checks', async () => {
  let migrations: Diagnostic['status'] = 'invalid';
  let opencode: Diagnostic['status'] = 'ready';
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check,
      status: check.id === 'migrations' ? migrations : check.id === 'opencode' ? opencode : 'ready',
    }));
    if (command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.click(await screen.findByRole('button', { name: 'Local session only — history off • Connect Postgres' }));
  const checkButton = await screen.findByRole<HTMLButtonElement>('button', { name: 'Check again' });
  await waitFor(() => expect(checkButton.disabled).toBe(false));
  const statusOf = (name: string) => within(screen.getByRole('heading', { name }).closest('li')!);
  migrations = 'ready';
  fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
  await statusOf('Migrations').findByText('ready');
  opencode = 'unavailable';
  fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
  await statusOf('OpenCode').findByText('unavailable');
  migrations = 'unavailable';
  fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
  await statusOf('Migrations').findByText('unavailable');
  closeSettingsDialog();
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.getByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' })).toBeTruthy();
});

test('shares one startup readiness check between Settings and the document controls', async () => {
  window.location.hash = '#/settings';
  let finishCheck!: (value: Diagnostic[]) => void;
  const pending = new Promise<Diagnostic[]>(resolve => { finishCheck = resolve; });
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return pending;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByText('Saved settings loaded. Checks use saved settings only.');
  await act(async () => {});
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'run_diagnostics')).toHaveLength(1);
  await act(async () => finishCheck(checks.map(check => ({ ...check, status: 'ready', message: `${check.id} is ready.` }))));
  expect(screen.getByRole('button', { name: 'Local storage PostgreSQL · History on' })).toBeTruthy();
  await openSettingsDialog(checksButton, checksTitle);
  await screen.findByText('opencode is ready.');
  closeSettingsDialog();
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.getByRole('button', { name: 'History on • OpenCode connected' })).toBeTruthy();
});

test.each(['focus', 'visibility', 'settings'])('recovers document generation after a transient OpenCode outage through %s without restarting', async recovery => {
  let opencode: Diagnostic['status'] = 'ready';
  const report = { score: 90, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const savedCv = { id: '11', kind: 'cv', content: '# Saved CV', generatedContent: '# Saved CV', updatedAt: 'now' };
  const evaluation = { id: '1', posting: 'Rust engineer', lifecycle: 'accepted', acceptedReport: report, reportRunId: '2', createdAt: 'now',
    snapshots: [], runs: [{ id: '2', lifecycle: 'completed', model: 'jev', effort: 'structured-decision' }], documents: [savedCv] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: { ...config, documentGenerator: 'opencode' }, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'opencode' ? opencode : 'ready' }));
    if (command === 'load_evaluation') return evaluation;
    if (command === 'generate_documents') {
      if (opencode !== 'ready') throw { code: 'opencode_unavailable', message: 'SECRET provider details' };
      return [{ ...savedCv, id: '12', kind: 'cover_letter', content: '# Recovered letter' }];
    }
    throw new Error('Unexpected command');
  });
  const view = render(<App />);
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  await openEvaluationInMain('1');
  await screen.findByDisplayValue('# Saved CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Unsaved CV edit' } });
  opencode = 'unavailable';
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  await screen.findByRole('button', { name: 'History on • Connect OpenCode' });
  expect((screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.queryByText(/Install it and retry/)).toBeNull();
  expect(document.body.textContent).not.toContain('SECRET');

  opencode = 'ready';
  if (recovery === 'focus') fireEvent.focus(window);
  else if (recovery === 'visibility') {
    const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
    fireEvent(document, new Event('visibilitychange'));
    visibility.mockRestore();
  }
  else fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
  if (recovery === 'settings') {
    await screen.findByText(/Saved settings loaded/);
    await openSettingsDialog(checksButton, checksTitle);
    const opencodeCheck = within(screen.getByRole('heading', { name: 'OpenCode' }).closest('li')!);
    await opencodeCheck.findByText('ready');
    closeSettingsDialog();
    fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  }
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  await waitFor(() => expect((screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement).disabled).toBe(false));
  expect(screen.queryByText(/OpenCode could not be reached/)).toBeNull();
  expect(screen.getByDisplayValue('# Unsaved CV edit')).toBeTruthy();
  expect(screen.getByRole('main', { name: 'Accepted report' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Generate cover letter' }));
  await screen.findByDisplayValue('# Recovered letter');
  view.unmount();
  vi.mocked(listen).mockClear();
  render(<App />);
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  await openEvaluationInMain('1');
  await screen.findByDisplayValue('# Saved CV');
  expect((screen.getByRole('button', { name: 'Generate cover letter' }) as HTMLButtonElement).disabled).toBe(false);
  expect(screen.queryByText(/OpenCode could not be reached/)).toBeNull();
});

test.each([
  ['evaluation', 'jev'],
  ['settings', 'clef-flash'],
] as const)('rechecks unavailable %s decision engine automatically on the %s page and stops after recovery', async (page, id) => {
  vi.useFakeTimers();
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  window.location.hash = page === 'evaluation' ? '' : `#/${page}`;
  let engine: Diagnostic['status'] = 'unavailable';
  let checksCount = 0;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') {
      checksCount++;
      const base = checks.map(check => check.id === 'jev' ? { ...check, status: id === 'jev' ? engine : 'missing' as const,
        message: id === 'jev' && engine !== 'ready' ? 'clef-flash is unavailable or its bounded check failed. Check connectivity.' : check.message } : check);
      if (id === 'clef-flash') return [...base, { id, status: engine, message: engine === 'ready' ? 'clef-flash authenticated successfully.' : 'clef-flash is unavailable or its bounded check failed. Check connectivity.' }];
      return base;
    }
    if (command === 'list_evaluations' || command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  await act(async () => { render(<App />); });
  const initialChecks = checksCount;
  expect(initialChecks).toBeGreaterThan(0);
  if (page === 'settings') {
    fireEvent.click(screen.getByRole('button', { name: checksButton }));
    expect(screen.getByText(/Check connectivity/)).toBeTruthy();
    expect(screen.getByText(/recheck automatically|retry every minute/i)).toBeTruthy();
    closeSettingsDialog();
    fireEvent.click(screen.getByRole('button', { name: careerCard }));
    fireEvent.change(screen.getByLabelText('Read-only folder'), { target: { value: 'Unsaved source edit' } });
  }
  if (page === 'evaluation') {
    fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust required' } });
    expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(true);
  }
  await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
  expect(checksCount).toBe(initialChecks + 1);
  await act(async () => { await vi.advanceTimersByTimeAsync(59_999); });
  expect(checksCount).toBe(initialChecks + 1);
  engine = 'ready';
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  expect(checksCount).toBe(initialChecks + 2);
  if (page === 'settings') {
    expect((screen.getByLabelText('Read-only folder') as HTMLInputElement).value).toBe('Unsaved source edit');
    closeSettingsDialog('Cancel');
    fireEvent.click(screen.getByRole('button', { name: checksButton }));
    expect(screen.getByText('clef-flash authenticated successfully.')).toBeTruthy();
  }
  if (page === 'evaluation') expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false);
  await act(async () => { await vi.advanceTimersByTimeAsync(180_000); });
  expect(checksCount).toBe(initialChecks + 2);
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
});

test('pauses decision-engine recovery while hidden, shares foreground/connectivity checks, and cleans up on unmount', async () => {
  vi.useFakeTimers();
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  window.location.hash = '#/settings';
  let pending: Promise<Diagnostic[]> | undefined;
  let finishCheck!: (checks: Diagnostic[]) => void;
  let checksCount = 0;
  const unavailable: Diagnostic[] = [...checks.map(check => check.id === 'jev' ? { ...check, status: 'missing' as const } : check),
    { id: 'clef-flash', status: 'unavailable' as const, message: 'clef-flash is unavailable or its bounded check failed. Check connectivity.' }];
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') { checksCount++; return pending ?? unavailable; }
    if (command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  let view!: ReturnType<typeof render>;
  await act(async () => { view = render(<App />); });
  const initialChecks = checksCount;
  await act(async () => {
    await vi.advanceTimersByTimeAsync(120_000);
    fireEvent(window, new Event('online'));
    fireEvent.focus(window);
  });
  expect(checksCount).toBe(initialChecks);
  pending = new Promise(resolve => { finishCheck = resolve; });
  visibility.mockReturnValue('visible');
  await act(async () => {
    fireEvent(document, new Event('visibilitychange'));
    fireEvent.focus(window);
    fireEvent(window, new Event('online'));
  });
  expect(checksCount).toBe(initialChecks + 1);
  await act(async () => { finishCheck(unavailable); });
  view.unmount();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(120_000);
    fireEvent.focus(window);
    fireEvent(window, new Event('online'));
  });
  expect(checksCount).toBe(initialChecks + 1);
});

test.each(['missing', 'unavailable'].flatMap(status => [false, true].flatMap(postgres =>
  [false, true].map(opencode => ({ status, postgres, opencode })),
)))('blocks Evaluation with a Jev setup prompt ($status, Postgres $postgres, OpenCode $opencode)', async ({ status, postgres, opencode }) => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: jevConfig, diagnostic: missing };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'jev' ? status
      : check.id === 'opencode' ? (opencode ? 'ready' : 'missing')
      : ['postgres', 'migrations'].includes(check.id) ? (postgres ? 'ready' : 'missing') : check.status }));
    if (command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust required' } });
  await screen.findByRole('button', { name: 'Set up or check Jev' });
  expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(true);
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
  expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Set up or check Jev' }));
  await screen.findByRole('dialog', { name: checksTitle });
});

test.each([false, true].flatMap(postgres => [false, true].map(opencode => ({ postgres, opencode }))))(
  'fails closed when Jev goes down after readiness (Postgres $postgres, OpenCode $opencode)', async ({ postgres, opencode }) => {
  let failed = false;
  const id = postgres ? '43' : 'session-43';
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: jevConfig, diagnostic: missing };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: check.id === 'jev' ? (failed ? 'unavailable' : 'ready')
      : check.id === 'opencode' ? (opencode ? 'ready' : 'missing')
      : ['postgres', 'migrations'].includes(check.id) ? (postgres ? 'ready' : 'missing') : check.status }));
    if (command === 'start_evaluation') {
      failed = true;
      return { id, posting: 'Rust required', lifecycle: 'failed', acceptedReport: null, reportRunId: null,
        snapshots: [], documents: [], runs: [{ id, lifecycle: 'failed', model: 'unresolved', effort: 'structured-decision' }] };
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust required' } });
  await waitFor(() => expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText(/Run failed. No report was accepted; check the decision engine in Settings/);
  await screen.findByRole('button', { name: 'Set up or check Jev' });
  expect(screen.getByRole('heading', { name: `Run ${id}` })).toBeTruthy();
  expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
  expect(screen.queryByText(/possible points/)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Generate both' })).toBeNull();
  for (const name of ['Start Evaluation', 'Retry latest Run']) {
    expect((screen.getByRole('button', { name }) as HTMLButtonElement).disabled).toBe(true);
  }
});

test.each([
  ['have', 'I have this', 100, 'meets'],
  ['partially_have', 'I partially have this', 50, 'partially_meets'],
  ['have_not', "I don't have this", 0, 'misses'],
] as const)('recalculates a session %s in a new Run and drops it on remount', async (verdict, label, score, status) => {
  const report = { score: 0, recommendation: 'Insufficient evidence', criteria: [{ title: 'German B2', weight: 100, status: 'unknown', rationale: 'No evidence.', evidence: [] }],
    strengths: [], gaps: [], uncertainty: ['German B2'], conflicts: [], actions: [], sources: [] };
  const run = { id: 'session-run-1', lifecycle: 'completed', model: 'jev', effort: 'structured-decision' };
  const evaluation = { id: 'session-eval-1', posting: 'German B2', lifecycle: 'accepted', acceptedReport: report, reportRunId: run.id,
    snapshots: [], runs: [run], documents: [] };
  const sealed = JSON.stringify(evaluation);
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'start_evaluation') return evaluation;
    if (command === 'list_evaluations') return [];
    if (command === 'recalculate_evaluation') return { ...evaluation, reportRunId: 'session-run-2',
      acceptedReport: { ...report, score, criteria: [{ ...report.criteria[0], status,
        qualification: { verdict, source: 'confirmed_by_you' } }], uncertainty: verdict === 'partially_have' ? ['German B2'] : [] },
      runs: [run, { ...run, id: 'session-run-2', priorRunId: run.id, model: 'jobfinder.local', effort: 'user-confirmation',
        diagnostics: [{ position: 0, kind: 'confirmations', content: [], recordedAt: 'now' }] }] };
    throw new Error('Unexpected command');
  });
  const view = render(<App />);
  await screen.findByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'German B2' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  fireEvent.click(await screen.findByRole('button', { name: label }));
  expect(screen.getByText(`Pending: ${label}`)).toBeTruthy();
  expect(screen.getByRole('img', { name: 'Match score: 0 out of 100' })).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('recalculate_evaluation', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Recalculate' }));
  await screen.findByText('Recalculated in Run session-run-2. Session only; qualifications are not remembered.');
  expect(invoke).toHaveBeenCalledWith('recalculate_evaluation', { evaluation_id: evaluation.id, prior_run_id: run.id,
    confirmations: [{ criterionIndex: 0, verdict }] });
  expect(screen.getByText('Evaluation · Run session-run-2')).toBeTruthy();
  expect(screen.getByText('Accepted · jobfinder.local · user-confirmation')).toBeTruthy();
  await openEvidence('German B2');
  expect(screen.getByText(`${score} / 100 possible points`)).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Run session-run-1' })).toBeTruthy();
  expect(screen.getByText('recalculates Run session-run-1')).toBeTruthy();
  expect(screen.queryByText(/Pending:/)).toBeNull();
  expect(screen.getByText('confirmed by you', { exact: true })).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith('remember_qualification', expect.anything());
  expect(JSON.stringify(evaluation)).toBe(sealed);
  view.unmount();
  render(<App />);
  await screen.findByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' });
  expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Run history' })).toBeNull();
  expect(screen.queryByText(/Pending:/)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Recalculate' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText(/No Evaluations saved yet/);
});

test.each(['Settings', 'Local History'])('keeps session confirmations in a new Run and discards the displayed report when Postgres connects through %s', async page => {
  const report = { score: 0, recommendation: 'Insufficient evidence', criteria: [{ title: 'German B2', weight: 100, status: 'unknown', rationale: 'No evidence.', evidence: [] }],
    strengths: [], gaps: [], uncertainty: ['German B2'], conflicts: [], actions: [], sources: [] };
  const run = { id: 'session-run-1', lifecycle: 'completed', model: 'jev', effort: 'structured-decision' };
  const evaluation = { id: 'session-eval-1', posting: 'German B2', lifecycle: 'accepted', acceptedReport: report, reportRunId: run.id,
    snapshots: [], runs: [run], documents: [] };
  let connected = false;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return checks.map(check => connected && ['postgres', 'migrations'].includes(check.id) ? { ...check, status: 'ready' } : check);
    if (command === 'load_evaluation') return evaluation;
    if (command === 'list_remembered_qualifications' || command === 'list_evaluations') return [];
    if (command === 'recalculate_evaluation') return { ...evaluation, reportRunId: 'session-run-2', acceptedReport: { ...report, score: 50 },
      runs: [run, { ...run, id: 'session-run-2', priorRunId: run.id, effort: 'user-confirmation' }] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openEvaluationInMain(evaluation.id);
  fireEvent.click(await screen.findByRole('button', { name: 'I partially have this' }));
  fireEvent.click(screen.getByRole('button', { name: 'Recalculate' }));
  await screen.findByText('Recalculated in Run session-run-2. Session only; qualifications are not remembered.');
  expect(invoke).toHaveBeenCalledWith('recalculate_evaluation', { evaluation_id: evaluation.id, prior_run_id: run.id,
    confirmations: [{ criterionIndex: 0, verdict: 'partially_have' }] });
  expect(invoke).not.toHaveBeenCalledWith('remember_qualification', expect.anything());
  expect((screen.getByRole('button', { name: 'Generate both' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: page }));
  if (page === 'Settings') {
    await openSettingsDialog(/^Local storage /, 'Local storage');
    expect(screen.getByText(/Connecting Postgres starts history with future Evaluations; session work is not migrated/)).toBeTruthy();
    closeSettingsDialog('Cancel');
    await openSettingsDialog(checksButton, checksTitle);
    await screen.findByText(checks[4].message);
  }
  else {
    await screen.findByText(/No Evaluations saved yet/);
    expect(screen.getByText(/Connect Postgres for future Evaluations; session work is not migrated/)).toBeTruthy();
    await waitFor(() => expect((screen.getByRole('button', { name: 'Refresh' }) as HTMLButtonElement).disabled).toBe(false));
  }
  connected = true;
  fireEvent.click(screen.getByRole('button', { name: page === 'Settings' ? 'Check again' : 'Refresh' }));
  if (page === 'Settings') {
    await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Check again' }).disabled).toBe(false));
    closeSettingsDialog();
    await screen.findByRole('button', { name: 'Local storage PostgreSQL · History on' });
  } else await screen.findByRole('button', { name: 'History on • Connect OpenCode' });
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Run history' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Recalculate' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await screen.findByText(/No Evaluations saved yet/);
});

test('a delayed ready diagnostic cannot discard a newer fallback Evaluation', async () => {
  let checksCount = 0;
  let evaluationsCount = 0;
  let finishOldCheck!: (value: Diagnostic[]) => void;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') {
      if (++checksCount === 2) return new Promise<Diagnostic[]>(resolve => { finishOldCheck = resolve; });
      return checks;
    }
    if (command === 'start_evaluation') return {
      id: `session-${++evaluationsCount}`, posting: 'Rust', lifecycle: 'accepted', snapshots: [], documents: [],
      runs: [{ id: `session-run-${evaluationsCount}`, lifecycle: 'completed' }],
      acceptedReport: { score: 100, recommendation: `Session report ${evaluationsCount}`, criteria: [],
        strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] },
    };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust' } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Session report 1');
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Session report 2');
  await act(async () => { finishOldCheck(checks.map(check => ({ ...check, status: 'ready' }))); });
  expect(screen.getByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' })).toBeTruthy();
  expect(screen.getByText('Session report 2')).toBeTruthy();
});

test('retrying an expired session during a pending History check clears the report and refreshes the pill', async () => {
  let checksCount = 0;
  let finishHistoryCheck!: (value: Diagnostic[]) => void;
  const readyChecks = checks.map(check => ({ ...check, status: 'ready' as const }));
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') {
      if (++checksCount === 1) return checks;
      if (checksCount === 2) return new Promise<Diagnostic[]>(resolve => { finishHistoryCheck = resolve; });
      return readyChecks;
    }
    if (command === 'list_evaluations') return [];
    if (command === 'retry_evaluation') throw { code: 'not_found', message: 'SECRET' };
    if (command === 'load_evaluation') return {
      id: 'session-old', posting: 'Rust', lifecycle: 'accepted', snapshots: [], documents: [],
      runs: [{ id: 'session-run', lifecycle: 'completed' }],
      acceptedReport: { score: 100, recommendation: 'Old session report', criteria: [],
        strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] },
    };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'Local session only — history off • Connect Postgres / OpenCode' });
  await openEvaluationInMain('session-old');
  await screen.findByText('Old session report');
  fireEvent.click(screen.getByRole('button', { name: 'Local History' }));
  await waitFor(() => expect(checksCount).toBe(2));
  fireEvent.click(screen.getByRole('button', { name: 'Back to Evaluation' }));
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await screen.findByText(/This Evaluation is no longer available/);
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  await act(async () => { finishHistoryCheck(readyChecks); });
  expect(screen.queryByRole('main', { name: 'Accepted report' })).toBeNull();
  expect(document.body.textContent).not.toContain('SECRET');
});

test('local sidecar Provider shows local-only privacy, setup hint, and persists localhost defaults', async () => {
  window.location.hash = '#/settings';
  const localEndpoint = 'http://127.0.0.1:8080/v1/systemone';
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config: persisted, defaults: { ...config, repository: '', careerMaterialPaths: [] }, diagnostic: missing };
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'run_diagnostics') return checks;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await openSettingsDialog(setupTitle);
  const provider = screen.getByLabelText('Decision-engine provider') as HTMLSelectElement;
  fireEvent.change(provider, { target: { value: 'local' } });
  expect(screen.getByText(/Local-only: Career Materials stay on this device/)).toBeTruthy();
  expect(screen.getByText(/^llama-server -m/)).toBeTruthy();
  expect(screen.getByText(/native SystemOne API/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Local engine setup'), { target: { value: 'Kev-0.8B' } });
  expect(screen.getByText(/^llama-server -m Kev-0.8B-Q8_0.gguf --alias Kev-0.8B-Q8_0/)).toBeTruthy();
  expect(screen.getByText(/Restart the sidecar/)).toBeTruthy();
  expect((screen.getByLabelText('Decision-engine endpoint') as HTMLInputElement).value).toBe(localEndpoint);
  fireEvent.change(screen.getByLabelText('General information repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('English Primary CV'), { target: { value: config.careerMaterialPaths[0] } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_config', { config: expect.objectContaining({ decisionProvider: 'local', decisionEndpoint: localEndpoint }) });
  expect(invoke).not.toHaveBeenCalledWith('save_decision_key', expect.anything());
});

test('a ready local sidecar unlocks Evaluation start without any hosted key', async () => {
  const ready: Diagnostic[] = [{ ...missing, status: 'ready' },
    { id: 'opencode', status: 'missing', message: 'Install OpenCode for documents only.' },
    { id: 'local', status: 'ready', message: 'Local sidecar is ready. Career Materials stay on this device.' },
    { id: 'postgres', status: 'unavailable', message: 'Start the local PostgreSQL service.' },
    { id: 'migrations', status: 'missing', message: 'Save valid local settings before verifying Evaluation storage; migrations apply automatically.' },
  ];
  const localConfig: Config = { ...config, decisionProvider: 'local', decisionEndpoint: 'http://127.0.0.1:8080/v1/systemone' };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: localConfig, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return ready;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Senior engineer posting' } });
  expect((screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement).disabled).toBe(false);
});

test('unavailable local sidecar blocks Evaluation until a foreground recheck recovers', async () => {
  let recovered = false;
  let checksCount = 0;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config: { ...config, decisionProvider: 'local', decisionEndpoint: 'http://127.0.0.1:8080/v1/systemone' }, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') {
      checksCount++;
      return checks.filter(item => item.id !== 'jev').concat({ id: 'local', status: recovered ? 'ready' : 'unavailable', message: recovered ? 'Local sidecar is ready.' : 'Start llama-server at http://127.0.0.1:8080/v1/systemone.' });
    }
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await waitFor(() => expect(checksCount).toBeGreaterThan(0));
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Senior engineer posting' } });
  const start = screen.getByRole('button', { name: 'Start Evaluation' }) as HTMLButtonElement;
  expect(start.disabled).toBe(true);
  fireEvent.click(start);
  fireEvent.submit(start.form!);
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'start_evaluation')).toBe(false);
  recovered = true;
  fireEvent(window, new Event('focus'));
  await waitFor(() => expect(start.disabled).toBe(false));
  expect(checksCount).toBeGreaterThan(1);
});

test.each(['Julia-1-local', 'Kev-0.8B-Q8_0'])('local run shows returned %s identity with local-only privacy under Technical details', async model => {
  const raw = JSON.stringify({ model, answers: {} });
  const evaluation = { id: '2', posting: 'Rust experience', lifecycle: 'completed', acceptedReport: null, createdAt: 'now', snapshots: [], documents: [],
    runs: [{ id: '2', priorRunId: null, lifecycle: 'completed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1', model,
      provider: 'local', endpoint: 'http://127.0.0.1:8080/v1/systemone', effort: 'structured-decision',
      diagnostics: [
        { position: 0, kind: 'local', content: Array.from(new TextEncoder().encode(raw)), recordedAt: 'now' },
      ] }] };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'load_evaluation') return evaluation;
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('2');
  await screen.findByText('Technical details');
  expect(screen.queryByText(raw)).toBeNull();
  fireEvent.click(screen.getByText('Technical details'));
  expect((await screen.findByLabelText('local diagnostic')).textContent).toBe(raw);
  expect(screen.getByText(model)).toBeTruthy();
  expect(screen.getByText(/Local-only: Career Materials stay on this device/)).toBeTruthy();
});

test('shows a distinct daily-reset message for spent clef-flash allocation and keeps automatic recheck', async () => {
  vi.useFakeTimers();
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  window.location.hash = '#/settings';
  const quota = 'clef-flash daily free allocation is spent (10,000 Neurons/day). Retry after the daily reset at 00:00 UTC; jobFinder will recheck automatically while the window is visible. Or switch Provider: Evaluations stay retryable with frozen inputs.';
  let engine: Diagnostic['status'] = 'unavailable';
  let checksCount = 0;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') {
      checksCount++;
      return [...checks, { id: 'clef-flash', status: engine, message: engine === 'ready' ? 'clef-flash authenticated successfully.' : quota }];
    }
    if (command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  await act(async () => { render(<App />); });
  fireEvent.click(screen.getByRole('button', { name: checksButton }));
  const initialChecks = checksCount;
  expect(initialChecks).toBeGreaterThan(0);
  expect(screen.getByText(/daily free allocation is spent/)).toBeTruthy();
  expect(screen.queryByText(/Replace it in setup/)).toBeNull();
  expect(screen.queryByText(/Check connectivity/)).toBeNull();
  await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
  expect(checksCount).toBe(initialChecks + 1);
  engine = 'ready';
  await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
  expect(screen.getByText('clef-flash authenticated successfully.')).toBeTruthy();
  await act(async () => { await vi.advanceTimersByTimeAsync(180_000); });
  expect(checksCount).toBe(initialChecks + 2);
});

test('a quota-spent Evaluation stays retryable with frozen inputs after the daily reset', async () => {
  const quota: Diagnostic = { id: 'clef-flash', status: 'unavailable',
    message: 'clef-flash daily free allocation is spent (10,000 Neurons/day). Retry after the daily reset at 00:00 UTC.' };
  const failedRun = { id: '7', priorRunId: null, lifecycle: 'failed', promptVersion: 'evaluation.jev.v2', contractVersion: 'jobfinder.jev.v1',
    model: 'unresolved', provider: 'clef-flash', endpoint: config.decisionEndpoint, effort: 'structured-decision', diagnostics: [] };
  const failed = { id: '7', posting: 'Rust required', lifecycle: 'failed', acceptedReport: null, reportRunId: null,
    createdAt: 'now', snapshots: [], documents: [], runs: [failedRun] };
  let reset = false;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') {
      const base = checks.map(check => check.id === 'jev' ? { ...check, status: 'missing' as const } : check);
      return reset ? [...base, { id: 'clef-flash', status: 'ready' as const, message: 'clef-flash authenticated successfully.' }] : [...base, quota];
    }
    if (command === 'load_evaluation') return failed;
    if (command === 'retry_evaluation') return { ...failed, runs: [...failed.runs, { ...failedRun, id: '8', priorRunId: '7' }] };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('heading', startHeading);
  await openEvaluationInMain('7');
  await waitFor(() => expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('Rust required'));
  expect((screen.getByRole('button', { name: 'Retry latest Run' }) as HTMLButtonElement).disabled).toBe(true);
  reset = true;
  fireEvent.focus(window);
  await waitFor(() => expect((screen.getByRole('button', { name: 'Retry latest Run' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole('button', { name: 'Retry latest Run' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('retry_evaluation', {
    evaluation_id: '7', prior_run_id: '7', timeout_ms: null, on_event: {},
  }));
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).value).toBe('Rust required');
  expect(await screen.findByText(/retries Run 7/)).toBeTruthy();
});

test('Settings shows Jev 402 billing copy with a manual switch suggestion', async () => {
  const billing: Diagnostic = { id: 'jev', status: 'unavailable', message: 'TypeSafe requires payment or available API credits (HTTP 402). Check billing/credits for the saved key\u2019s account, or switch the decision-engine Provider to the free-tier hosted option in Settings.' };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return [...checks.filter(check => check.id !== 'jev'), billing];
    if (command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  window.location.hash = '#/settings';
  render(<App />);
  await openSettingsDialog(checksButton, checksTitle);
  await screen.findByText(/HTTP 402/);
  expect(screen.getByText(/billing/i)).toBeTruthy();
  expect(screen.getByText(/switch/i)).toBeTruthy();
});

test('Evaluation suggests a manual provider switch on Jev 402 and never switches automatically', async () => {
  const billing: Diagnostic = { id: 'jev', status: 'unavailable', message: 'TypeSafe requires payment or available API credits (HTTP 402). Check billing/credits for the saved key\u2019s account, or switch the decision-engine Provider to the free-tier hosted option in Settings.' };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: missing };
    if (command === 'run_diagnostics') return [...checks.filter(check => check.id !== 'jev'), billing];
    if (command === 'list_evaluations' || command === 'list_remembered_qualifications') return [];
    throw new Error('Unexpected command');
  });
  render(<App />);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Rust required' } });
  await screen.findByText(/HTTP 402/);
  expect(screen.getByText(/billing/i)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: /switch provider/i }));
  await screen.findByRole('dialog', { name: 'Decision engine' });
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  expect(invoke).not.toHaveBeenCalledWith('save_decision_key', expect.anything());
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
});

test.each([
  ['CV', ['cv']],
  ['cover letter', ['cover_letter']],
  ['both', ['cv', 'cover_letter']],
])('tailors a new posting after generating an evaluated CV: %s', async (label, kinds) => {
  const report = { score: 100, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const evaluation = { id: '40', posting: 'Rust engineer', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [{ id: '41', lifecycle: 'completed', model: 'fake-jev', effort: 'structured-decision' }], documents: [] };
  const savedCv = { id: '42', kind: 'cv', generatedContent: '# Rust CV', content: '# Rust CV', updatedAt: 'now' };
  let generated = false;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'start_evaluation') return evaluation;
    if (command === 'generate_documents') {
      if (generated) throw { code: 'conflict' };
      generated = true;
      return [savedCv];
    }
    if (command === 'generate_documents_direct') return { documents: (args as { request: { kinds: string[] } }).request.kinds
      .map(kind => ({ kind, content: `# Frontend ${kind}` })), explanation: null };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Evaluation accepted. Report accepted with score 100/100.');
  await clickGenerate('Generate CV');
  await screen.findByDisplayValue('# Rust CV');
  fireEvent.change(screen.getByLabelText('CV'), { target: { value: '# Unsaved Rust edit' } });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Junior frontend posting' } });
  await clickGenerate(new RegExp(`^Generate (?:tailored )?${label}$`, 'i'));
  expect((screen.getByLabelText('Job posting') as HTMLTextAreaElement).disabled).toBe(true);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('generate_documents_direct', {
    request: { posting: 'Junior frontend posting', paths: config.careerMaterialPaths, kinds, generator: 'algorithm' },
  }));
  for (const kind of kinds) expect(await screen.findByDisplayValue(`# Frontend ${kind}`)).toBeTruthy();
  expect(screen.queryByRole('textbox', { name: 'CV' })).toBeNull();
  expect(document.querySelectorAll('.document-print-sheet')).toHaveLength(1);
  expect(screen.getAllByRole('button', { name: 'Print / Save as PDF' })).toHaveLength(kinds.length);
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'start_evaluation')).toHaveLength(1);
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'generate_documents')).toHaveLength(1);
  expect(screen.queryByRole('button', { name: /^Replace / })).toBeNull();
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  expect((screen.getByLabelText('CV') as HTMLTextAreaElement).value).toBe('# Unsaved Rust edit');
  expect(screen.queryByLabelText('Tailored CV')).toBeNull();
  expect(screen.queryByLabelText('Tailored cover letter')).toBeNull();
});

test.each([
  ['cv', ['cv']],
  ['cover_letter', ['cover_letter']],
  ['both', ['cv', 'cover_letter']],
] as const)('start screen tailors %s without any evaluation', async (output, kinds) => {
  const ready = checks.map(check => check.id === 'opencode' ? { ...check, status: 'ready' } : check.id === 'jev' ? { ...check, status: 'missing' } : check);
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'load_config') return { config, diagnostic: { id: 'configuration', status: 'ready', message: 'Settings loaded.' } };
    if (command === 'run_diagnostics') return ready;
    if (command === 'generate_documents_direct') return { documents: kinds.map(kind => ({ kind, content: `# Tailored ${kind}` })), explanation: null };
    throw new Error('Unexpected command');
  });
  render(<App />);
  showDocuments();
  chooseOutput(output);
  expect(await screen.findByText('Paste the job posting above first.')).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>('button', { name: directGenerate }).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Junior frontend posting' } });
  await clickGenerate(directGenerate);
  for (const kind of kinds) {
    expect((await openTailoredDraft(kind)).value).toBe(`# Tailored ${kind}`);
    closeTailoredDraft();
  }
  expect(invoke).toHaveBeenCalledWith('generate_documents_direct', { request: { posting: 'Junior frontend posting', paths: config.careerMaterialPaths, kinds, generator: 'algorithm' } });
  expect(invoke).not.toHaveBeenCalledWith('start_evaluation', expect.anything());
  expect(screen.getByText(/Tailored drafts ready\. They are not saved/)).toBeTruthy();
  expect(screen.queryByText(/Drafts are tailored precisely/)).toBeNull();
});

const companySuggestion = { name: 'Contoso', role: 'Frontend Developer', focus: 'builds shop software', sourceText: '', germanSection: false, websiteCandidates: [] };

test('start screen suggests company details when the posting field is left and sends them with a tailored letter', async () => {
  const ready = checks.map(check => check.id === 'opencode' ? { ...check, status: 'ready' } : check.id === 'jev' ? { ...check, status: 'missing' } : check);
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { id: 'configuration', status: 'ready', message: 'Settings loaded.' } };
    if (command === 'run_diagnostics') return ready;
    if (command === 'suggest_company_context') return companySuggestion;
    if (command === 'generate_documents_direct') return { documents: [{ kind: 'cover_letter', content: '# Tailored letter' }], explanation: null };
    throw new Error('Unexpected command');
  });
  const storage = vi.spyOn(Storage.prototype, 'setItem');
  render(<App />);
  showDocuments();
  chooseOutput('cover_letter');
  fireEvent.click(screen.getByText('Company details', { selector: 'summary' }));
  const posting = screen.getByLabelText('Job posting');
  fireEvent.change(posting, { target: { value: 'Junior frontend posting' } });
  expect(invoke).not.toHaveBeenCalledWith('suggest_company_context', expect.anything());
  fireEvent.blur(posting);
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Company' }) as HTMLInputElement).value).toBe('Contoso'));
  expect(invoke).toHaveBeenCalledWith('suggest_company_context', { posting: 'Junior frontend posting' });
  expect(screen.getByText('The letter will say: Contoso builds shop software.')).toBeTruthy();
  await clickGenerate(directGenerate);
  expect((await openTailoredDraft('cover_letter')).value).toBe('# Tailored letter');
  expect(invoke).toHaveBeenCalledWith('generate_documents_direct', { request: { posting: 'Junior frontend posting', paths: config.careerMaterialPaths, kinds: ['cover_letter'],
    generator: 'algorithm', company: { name: 'Contoso', role: 'Frontend Developer', focus: 'builds shop software', source: 'posting' } } });
  expect(invoke).not.toHaveBeenCalledWith('save_config', expect.anything());
  expect(storage).not.toHaveBeenCalled();
});

test('an accepted Evaluation prefills company details once and a changed posting is suggested on leaving the field', async () => {
  const report = { score: 100, recommendation: 'Strong match', criteria: [], strengths: [], gaps: [], uncertainty: [], conflicts: [], actions: [], sources: [] };
  const evaluation = { id: '40', posting: 'Rust engineer', lifecycle: 'accepted', acceptedReport: report, reportRunId: '41', createdAt: 'now',
    snapshots: [], runs: [{ id: '41', lifecycle: 'completed', model: 'fake-jev', effort: 'structured-decision' }], documents: [] };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks.map(check => ({ ...check, status: 'ready' }));
    if (command === 'start_evaluation') return evaluation;
    if (command === 'suggest_company_context') return (args as { posting: string }).posting === 'Rust engineer' ? companySuggestion : { ...companySuggestion, name: 'Fabrikam' };
    throw new Error('Unexpected command');
  });
  render(<App />);
  await screen.findByRole('button', { name: 'History on • OpenCode connected' });
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: evaluation.posting } });
  fireEvent.click(screen.getByRole('button', { name: 'Start Evaluation' }));
  await screen.findByText('Evaluation accepted. Report accepted with score 100/100.');
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Company' }) as HTMLInputElement).value).toBe('Contoso'));
  const suggestions = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'suggest_company_context');
  // Leaving the unchanged posting does not ask again for the same Evaluation.
  fireEvent.blur(screen.getByLabelText('Job posting'));
  fireEvent.change(screen.getByLabelText('Job posting'), { target: { value: 'Junior frontend posting' } });
  expect((screen.getByRole('textbox', { name: 'Company' }) as HTMLInputElement).value).toBe('');
  fireEvent.blur(screen.getByLabelText('Job posting'));
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Company' }) as HTMLInputElement).value).toBe('Fabrikam'));
  expect(suggestions()).toEqual([
    ['suggest_company_context', { posting: 'Rust engineer' }],
    ['suggest_company_context', { posting: 'Junior frontend posting' }],
  ]);
});
