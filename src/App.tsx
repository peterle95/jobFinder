import { useEffect, useState, type FormEvent } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';

export type Config = {
  repository: string;
  workingDirectory: string;
  careerMaterialPaths: string[];
  dbHost: string;
  dbPort: number;
  dbName: string;
  dbUser: string;
  passwordEnv: string;
};
export type Diagnostic = {
  id: string;
  status: 'ready' | 'missing' | 'invalid' | 'unavailable' | 'pending';
  message: string;
};
type Loaded = { config: Config | null; diagnostic: Diagnostic };
type SourceSnapshot = { sourcePath: string; content: number[]; byteLength: number; modifiedUnixMs: number | null };
const defaults: Config = {
  repository: '', workingDirectory: '', careerMaterialPaths: [], dbHost: '127.0.0.1', dbPort: 5432,
  dbName: 'jobfinder', dbUser: 'postgres', passwordEnv: '',
};

export default function App() {
  const [config, setConfig] = useState(defaults);
  const [savedConfig, setSavedConfig] = useState<Config | null>(null);
  const [snapshots, setSnapshots] = useState<SourceSnapshot[]>([]);
  const [diagnostics, setDiagnostics] = useState<Diagnostic[]>([]);
  const [busy, setBusy] = useState(true);
  const [notice, setNotice] = useState('Loading local setup...');
  const desktop = isTauri();

  async function refresh() {
    setDiagnostics(await invoke<Diagnostic[]>('run_diagnostics'));
  }

  useEffect(() => {
    if (!desktop) {
      setNotice('Browser preview only. Open the desktop app to save settings and run local checks.');
      setBusy(false);
      return;
    }
    async function load() {
      try {
        const loaded = await invoke<Loaded>('load_config');
        if (loaded.config) { setConfig(loaded.config); setSavedConfig(loaded.config); }
        setDiagnostics([loaded.diagnostic]);
        setNotice(loaded.config ? 'Saved settings loaded. Checks use saved settings only.' : 'Welcome. Add your local settings to begin.');
        await refresh();
      } catch {
        setNotice('Desktop setup could not be loaded. Restart jobFinder and check access to its app configuration folder.');
      } finally { setBusy(false); }
    }
    void load();
  }, [desktop]);

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try {
      const result = await invoke<Diagnostic>('save_config', { config });
      setNotice(result.message);
      if (result.status === 'ready') {
        setSavedConfig(null);
        setSnapshots([]);
        try { await refresh(); }
        catch { setNotice('Settings were saved, but diagnostics could not complete. Use Check saved settings to try again.'); }
        try {
          const saved = await invoke<Loaded>('load_config');
          if (saved.config) { setConfig(saved.config); setSavedConfig(saved.config); }
          else setNotice('Settings were saved, but the source boundary could not be reloaded. Review the paths and save again.');
        } catch { setNotice('Settings were saved, but the source boundary could not be reloaded. Restart jobFinder before processing.'); }
      }
      else setDiagnostics(previous => [result, ...previous.filter(item => item.id !== 'configuration')]);
    } catch {
      setNotice('Settings could not be saved. Restart jobFinder and check app configuration folder permissions.');
    } finally { setBusy(false); }
  }

  async function check() {
    setBusy(true);
    try { await refresh(); setNotice('Checks complete. Results apply to saved settings, not unsaved edits.'); }
    catch { setNotice('Checks could not complete. Restart the desktop app and try again.'); }
    finally { setBusy(false); }
  }

  async function checkSources() {
    if (!savedConfig) return;
    setBusy(true);
    try {
      const captured = await invoke<SourceSnapshot[]>('snapshot_sources', { paths: savedConfig.careerMaterialPaths });
      setSnapshots(captured);
      setNotice(`${captured.length} selected source${captured.length === 1 ? '' : 's'} read successfully into frozen snapshots.`);
    } catch {
      setSnapshots([]);
      setNotice('Selected sources could not be snapshotted. Restore missing files, remove invalid paths, save, and try again.');
    } finally { setBusy(false); }
  }

  function textField(key: Exclude<keyof Config, 'dbPort' | 'careerMaterialPaths'>, label: string, placeholder?: string) {
    return <label>{label}<input required={key !== 'passwordEnv'} value={config[key]} placeholder={placeholder}
      autoComplete="off" spellCheck={false}
      onChange={event => setConfig({ ...config, [key]: event.target.value })} /></label>;
  }

  return <div className="shell">
    <header><a className="brand" href="#main"><span aria-hidden="true">JF</span> jobFinder</a><span className="badge">Local workspace - Phase 3</span></header>
    <main id="main">
      <section className="intro"><p className="eyebrow">A clearer next move</p><h1>Your workspace.<br />Ready at your pace.</h1>
        <p>Connect your local tools first. Your career materials stay untouched; this phase checks setup and durable local storage, not job fit.</p></section>
      <div className="layout">
        <section className="glass setup" aria-labelledby="setup-title">
          <div className="section-heading"><div><p className="eyebrow">01 / Foundation</p><h2 id="setup-title">Make yourself at home</h2></div><span className="badge">On this device</span></div>
          <form onSubmit={save}>
            <fieldset disabled={busy || !desktop}><legend>Local directories</legend>
              {textField('repository', 'Obsidian repository', 'C:\\Users\\you\\Career')}
              {textField('workingDirectory', 'OpenCode working directory', 'C:\\Users\\you\\Workspace')}
              <label>Career-material files<textarea value={config.careerMaterialPaths.join('\n')} placeholder={'C:\\Users\\you\\CV.md\nC:\\Users\\you\\portfolio.pdf'}
                autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, careerMaterialPaths: event.target.value.split(/\r?\n/).map(path => path.trim()).filter(Boolean) })} /></label>
              <p className="helper">One absolute, existing file per line. The saved repository and exact files form the read-only source boundary. They must stay outside the writable working and app-data directories.</p>
            </fieldset>
            <fieldset disabled={busy || !desktop}><legend>Local PostgreSQL</legend>
              <div className="fields">{textField('dbHost', 'Host', '127.0.0.1')}
                <label>Port<input type="number" required min="1" max="65535" value={config.dbPort} onChange={event => setConfig({ ...config, dbPort: Number(event.target.value) })} /></label>
                {textField('dbName', 'Database')}{textField('dbUser', 'User')}
              </div>
              {textField('passwordEnv', 'Password environment variable (optional)', 'JOBFINDER_DB_PASSWORD')}
              <p className="helper">Enter a variable name, never a password or connection URL. Only 127.0.0.1, ::1, or localhost is allowed. Reachability runs SELECT 1; a separate check automatically verifies and applies embedded forward-only migrations.</p>
            </fieldset>
            <div className="actions"><button className="primary" disabled={busy || !desktop} type="submit">Save & check setup</button><span className="helper">Nonsecret settings only</span></div>
          </form>
          <p className="notice" role="status">{notice}</p>
        </section>
        <aside className="rail">
          {savedConfig && <section className="glass sources" aria-labelledby="sources-title" aria-busy={busy}>
            <p className="eyebrow">02 / Sources</p><h2 id="sources-title">Saved source boundary</h2>
            <p className="source-path"><strong>Obsidian repository</strong><span>{savedConfig.repository}</span></p>
            <h3>Explicit career materials</h3>
            {savedConfig.careerMaterialPaths.length ? <ul className="source-list">{savedConfig.careerMaterialPaths.map(path => <li key={path}>{path}</li>)}</ul> : <p className="helper">No explicit career-material files saved.</p>}
            <button type="button" onClick={() => void checkSources()} disabled={busy || !desktop || savedConfig.careerMaterialPaths.length === 0}>Check selected sources</button>
            {snapshots.length > 0 && <ul className="snapshot-list">{snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul>}
            <p className="helper">Checking reads exact bytes without changing source files. The backend persists snapshots only when its create Evaluation command succeeds; an Evaluation UI is not delivered yet.</p>
          </section>}
          <section className="glass checks" aria-labelledby="checks-title" aria-busy={busy}>
            <p className="eyebrow">03 / Readiness</p><h2 id="checks-title">A clear starting point</h2>
            <p className="helper">Checks run on launch and after saving. Availability is not compatibility.</p>
            <ul className="diagnostics">{diagnostics.map(item => <li key={item.id}>
              <div className="diagnostic-heading"><h3>{({ configuration: 'Configuration', opencode: 'OpenCode', postgres: 'PostgreSQL', migrations: 'Migrations' } as Record<string, string>)[item.id] ?? item.id}</h3><span className={`status ${item.status}`}>{item.status}</span></div>
              <p>{item.message}</p>
            </li>)}</ul>
            <button type="button" onClick={() => void check()} disabled={busy || !desktop}>{busy ? 'Checking...' : 'Check saved settings'}</button>
          </section>
          <section className="phase-note"><p className="eyebrow">A bounded next step</p><h2>Storage is ready.<br />The Evaluation desk comes next.</h2><p>The backend command boundary now stores immutable submitted postings and snapshots, linked Runs, lifecycle metadata, and diagnostics. The Evaluation UI, OpenCode adapter, reports, and Generated Documents are not delivered yet.</p><p>No sample scores. No simulated Runs.</p></section>
        </aside>
      </div>
    </main>
    <footer>Private by boundary. Local by design.<span>Windows-first - Read-only sources</span></footer>
  </div>;
}
