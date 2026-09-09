import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import App, { type Config, type Diagnostic } from './App';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn() }));
const config: Config = { repository: 'C:\\disposable\\sources', workingDirectory: 'C:\\disposable\\working', careerMaterialPaths: ['C:\\disposable\\cv.md'], dbHost: '127.0.0.1', dbPort: 5432, dbName: 'disposable', dbUser: 'test_user', passwordEnv: '' };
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
    if (command === 'load_config') return { config: persisted, diagnostic: missing };
    if (command === 'run_diagnostics') return checks;
    if (command === 'save_config') { persisted = (args as { config: Config }).config; return { id: 'configuration', status: 'ready', message: 'Settings saved.' }; }
    if (command === 'snapshot_sources') return [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }];
    throw new Error('Unexpected command');
  });
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

test('launches the production setup shell and shows actionable first-run diagnostics', async () => {
  render(<App />);
  expect(screen.getByRole('heading', { name: 'Make yourself at home' })).toBeTruthy();
  expect(await screen.findByText(/migrations apply automatically/)).toBeTruthy();
  expect(screen.getByText('Install OpenCode. Adapter compatibility is deferred to #11.')).toBeTruthy();
  expect(screen.getByText('Start the local PostgreSQL service.')).toBeTruthy();
  expect(screen.queryByRole('button', { name: /start evaluation/i })).toBeNull();
});

test('saves nonsecret form values, checks, and reloads the saved configuration after remount', async () => {
  const view = render(<App />);
  await screen.findByText(/migrations apply automatically/);
  fireEvent.change(screen.getByLabelText('Obsidian repository'), { target: { value: config.repository } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  fireEvent.change(screen.getByLabelText('Career-material files'), { target: { value: config.careerMaterialPaths[0] } });
  fireEvent.change(screen.getByLabelText('Database'), { target: { value: config.dbName } });
  fireEvent.change(screen.getByLabelText('User'), { target: { value: config.dbUser } });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText('Settings saved.');
  expect(invoke).toHaveBeenCalledWith('save_config', { config });
  view.unmount();
  vi.mocked(invoke).mockImplementation(async command => command === 'load_config' ? { config, diagnostic: { ...missing, status: 'ready' } } : checks);
  render(<App />);
  await waitFor(() => expect((screen.getByLabelText('Obsidian repository') as HTMLInputElement).value).toBe(config.repository));
  await screen.findByText(/migrations apply automatically/);
  fireEvent.click(screen.getByRole('button', { name: 'Check saved settings' }));
  await screen.findByText('Checks complete. Results apply to saved settings, not unsaved edits.');
});

test('reviews the saved source boundary before creating snapshots through the desktop command', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'load_config') return { config, diagnostic: { ...missing, status: 'ready' } };
    if (command === 'run_diagnostics') return checks;
    if (command === 'snapshot_sources') return [{ sourcePath: config.careerMaterialPaths[0], content: [67, 86], byteLength: 2, modifiedUnixMs: 1 }];
    throw new Error('Unexpected command');
  });
  render(<App />);
  expect(await screen.findByRole('heading', { name: 'Saved source boundary' })).toBeTruthy();
  expect(screen.getAllByText(config.careerMaterialPaths[0])).toHaveLength(2);
  expect(invoke).not.toHaveBeenCalledWith('snapshot_sources', expect.anything());
  fireEvent.click(screen.getByRole('button', { name: 'Check selected sources' }));
  expect(await screen.findByText('cv.md - 2 bytes')).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('snapshot_sources', { paths: config.careerMaterialPaths });
});

test('keeps invalid edits visible and never renders raw bridge errors', async () => {
  render(<App />);
  await screen.findByText(/migrations apply automatically/);
  fireEvent.change(screen.getByLabelText('Obsidian repository'), { target: { value: 'relative' } });
  fireEvent.change(screen.getByLabelText('OpenCode working directory'), { target: { value: config.workingDirectory } });
  vi.mocked(invoke).mockResolvedValueOnce({ id: 'configuration', status: 'invalid', message: 'Choose absolute directories.' });
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await waitFor(() => expect(screen.getByRole('status').textContent).toBe('Choose absolute directories.'));
  expect((screen.getByLabelText('Obsidian repository') as HTMLInputElement).value).toBe('relative');
  vi.mocked(invoke).mockRejectedValueOnce(new Error('postgres://user:SECRET@remote/db'));
  fireEvent.click(screen.getByRole('button', { name: 'Save & check setup' }));
  await screen.findByText(/Settings could not be saved/);
  expect(document.body.textContent).not.toContain('SECRET');
});

test('browser preview is explicitly disconnected, with no backend calls or pretend persistence', async () => {
  vi.mocked(isTauri).mockReturnValue(false);
  render(<App />);
  expect(await screen.findByText(/Browser preview only/)).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Save & check setup' }) as HTMLButtonElement).disabled).toBe(true);
  expect(invoke).not.toHaveBeenCalled();
});

test('does not report a failed save when only the subsequent checks fail', async () => {
  render(<App />);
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
