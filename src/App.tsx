import { lazy, Suspense, useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { emit, listen } from '@tauri-apps/api/event';
import CvPreview from './CvPreview';
import { DesignShell, StartView, ReportView, criterionExplanation, type DesignScreen } from './EvaluationViews';

const PrototypeGeneratedCv = import.meta.env.DEV ? lazy(() => import('./PrototypeGeneratedCv')) : null;
const PrototypeTutorial = import.meta.env.DEV ? lazy(() => import('./PrototypeTutorial')) : null;
const DesignPreview = import.meta.env.DEV ? lazy(() => import('./DesignPreview')) : null;

export const OPEN_EVALUATION_EVENT = 'jobfinder:open-evaluation';
export const HISTORY_CHANGED_EVENT = 'jobfinder:history-changed';

export type Config = {
  schemaVersion?: number;
  repository: string;
  workingDirectory: string;
  careerMaterialPaths: string[];
  dbHost: string;
  dbPort: number;
  dbName: string;
  dbUser: string;
  passwordEnv?: string;
  decisionProvider?: string;
  decisionEndpoint?: string;
  communityConsentEndpoint?: string | null;
};
export type Diagnostic = {
  id: string;
  status: 'ready' | 'missing' | 'invalid' | 'unavailable' | 'pending';
  message: string;
};
type Loaded = { config: Config | null; defaults?: Config; diagnostic: Diagnostic };
type SourceSnapshot = { sourcePath: string; content: number[]; byteLength: number; modifiedUnixMs: number | null };
type RequirementFilter = {
  algorithm: string; truncated: boolean;
  items: { requirement: { id: string; text: string; heading: string }; included: boolean; reason: string }[];
};
type RunEvent = { contractVersion: string; type: string; activity?: string; lifecycle?: string; outcome?: string; filter?: RequirementFilter };
type Evidence = { kind: string; source: string; excerpt?: string | null; url?: string | null };
type Verdict = 'have' | 'partially_have' | 'have_not';
const verdictLabels = { have: 'Have', partially_have: 'Partially have', have_not: 'Have not' };
const confirmationLabels = { have: 'I have this', partially_have: 'I partially have this', have_not: "I don't have this" };
type RememberedQualification = { normalizedStatement: string; verdict: Verdict; updatedAt: string };
export type Criterion = { title: string; weight: number; status: string; rationale: string; evidence: Evidence[];
  suggestion?: { statement: string; verdict: Verdict };
  qualification?: { verdict: Verdict; source: 'remembered' | 'confirmed_by_you'; statement?: string; matchKind?: 'exact' | 'semantic'; supportingQualifications?: { statement: string; verdict: Verdict }[] } };
export type Report = {
  score: number; recommendation: string; criteria: Criterion[];
  strengths: string[]; gaps: string[]; uncertainty: string[]; conflicts: string[]; actions: string[];
  sources: { title: string; url: string }[];
};
type RunDiagnostic = { position: number; kind: string; content: number[]; recordedAt: string };
export type Run = {
  id: string; priorRunId: string | null; lifecycle: string; promptVersion: string; contractVersion: string;
  model: string; provider?: string; endpoint?: string; effort: string; diagnostics?: RunDiagnostic[];
};
type GeneratedDocument = { id: string; kind: 'cv' | 'cover_letter'; generatedContent: string; content: string; updatedAt: string };
type DirectDocument = { kind: 'cv' | 'cover_letter'; content: string };
type Evaluation = {
    id: string; posting: string; lifecycle: string; acceptedReport: Report | null; reportRunId?: string | null; createdAt: string;
  snapshots: SourceSnapshot[]; runs: Run[]; documents: GeneratedDocument[];
};
type EvaluationHistory = Pick<Evaluation, 'id' | 'lifecycle' | 'createdAt'> & { title: string; score: number | null; recommendation: string | null };
const defaults: Config = {
  repository: '', workingDirectory: '', careerMaterialPaths: [], dbHost: '127.0.0.1', dbPort: 5432,
  schemaVersion: 2, dbName: 'jobfinder', dbUser: 'jobfinder',
  decisionProvider: 'jev',
  decisionEndpoint: 'https://api.typesafe.ai/v1/systemone',
};

// Mirror of backend provider_privacy (setup.rs): shown before picking and alongside Runs.
const layaEndpoint = 'https://api.laya.community/v1/systemone';
const localEndpointDefault = 'http://127.0.0.1:8080/v1/systemone';
const clefEndpointTemplate = 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-flash';
const clefOmniEndpointTemplate = 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-omni';
const providerPrivacy: Record<string, string> = {
  jev: 'Jev hosted: selected career text and retrieved saved statements leave the device to TypeSafe; OpenCode is needed only for documents.',
  'clef-flash': 'Free-tier hosted: selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets.',
  'clef-omni': 'Free-tier hosted (larger model): selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets. Uses roughly 4x the daily allocation per Run.',
  laya: 'Community endpoint: selected career text and retrieved saved statements leave the device to the community Provider, rate-limited per IP; requests may be stored. Avoid sensitive Career Materials.',
  local: 'Local-only: Career Materials stay on this device; no career text leaves the machine.',
};
const clefEndpointFor = (provider?: string) =>
  provider === 'clef-omni' ? clefOmniEndpointTemplate : clefEndpointTemplate;
const isClefProvider = (provider?: string) => provider === 'clef-flash' || provider === 'clef-omni';
const privacyFor = (provider?: string) =>
  (provider && providerPrivacy[provider]) ?? 'Hosted: selected career text and retrieved saved statements leave the device to the configured Provider.';
const isCommunityEndpoint = (endpoint?: string) => {
  try { return new URL(endpoint ?? '').hostname.replace(/\.$/, '') === 'api.laya.community'; }
  catch { return false; }
};

const sessionNote = 'Postgres and OpenCode are optional add-ons. Evaluate now; connect later for history and documents. Session work is discarded on restart.';
const opencodeUnavailableNotice = 'OpenCode could not be reached. Check its readiness in Settings, then retry; existing documents and edits are preserved.';
const storageReady = (diagnostics: Diagnostic[]) => ['postgres', 'migrations'].every(id => diagnostics.some(item => item.id === id && item.status === 'ready'));
const isSessionEvaluation = (evaluation: Evaluation | null) => evaluation?.id.startsWith('session-') ?? false;

function AddonStatus({ diagnostics, onSetup }: { diagnostics: Diagnostic[]; onSetup: () => void }) {
  const postgres = storageReady(diagnostics);
  const opencode = diagnostics.some(item => item.id === 'opencode' && item.status === 'ready');
  const missing = [!postgres && 'Postgres', !opencode && 'OpenCode'].filter(Boolean).join(' / ');
  return <button type="button" className="addon-status btn" onClick={onSetup}>
    {diagnostics.length === 0 ? 'Checking Postgres / OpenCode…' : `${postgres ? 'History on' : 'Local session only — history off'} • ${missing ? `Connect ${missing}` : 'OpenCode connected'}`}
  </button>;
}

function EvidencePassage({ item, requirement }: { item: Evidence; requirement: string }) {
  const words = (text: string) => (text.toLowerCase().match(/[\p{L}\p{N}+#.]+/gu) ?? []).map(word => word.replace(/\.+$/, ''));
  const terms = new Set(words(requirement).filter(word => word.length > 2 && ![
    'the', 'and', 'with', 'for', 'you', 'your', 'our', 'are', 'have', 'has', 'this', 'that',
    'experience', 'strong', 'knowledge', 'required', 'ability',
  ].includes(word)));
  const readable = (item.excerpt ?? '')
    .replace(/```[^\n]*\n?/g, '')
    .replace(/!?\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/^\s{0,3}(?:#{1,6}\s+|[-*+>]\s+)/gm, '')
    .replace(/[*`]/g, '').trim();
  // ponytail: keyword-ranked reading aid, not a second verdict; the full passage stays available for context and synonyms.
  const passages = readable.split(/\n+|(?<=[.!?])\s+(?=[\p{Lu}\d])/u).map(text => text.trim()).filter(Boolean);
  const ranked = passages.map((text, index) => ({ text, index, matches: new Set(words(text).filter(word => terms.has(word))).size }));
  const matching = ranked.filter(passage => passage.matches > 0);
  const preview = (matching.length ? matching : ranked).sort((a, b) => b.matches - a.matches || a.index - b.index)
    .slice(0, 3).sort((a, b) => a.index - b.index);
  return <li>
    <p className="evidence-source"><strong>{item.kind === 'local' ? item.source.split(/[\\/]/).pop() : item.source}</strong><span className="helper">{item.kind === 'local' ? 'Career material' : 'External source'}</span></p>
    {item.excerpt && <>
      <p className="helper">{matching.length ? 'Passages mentioning this requirement' : 'Source passage preview'} · shortened for readability</p>
      <blockquote>{preview.map(({ text, index }) => <p key={index}>{text.length > 360 ? `${text.slice(0, 360).replace(/\s+\S*$/, '')}…` : text}</p>)}</blockquote>
      <details><summary>View full cited passage and source</summary><p className="helper">{item.source}</p><blockquote className="original-excerpt">{item.excerpt}</blockquote></details>
    </>}
    {item.url && <a href={item.url}>{item.url}</a>}
  </li>;
}

function HistoryPanel({ history, historyNotice, busy, selectedId, searching, onRefresh, onSelect, onDelete, onClear }: {
  history: EvaluationHistory[]; historyNotice: string; busy: boolean; selectedId: string | null; searching: boolean;
  onRefresh: (search?: string) => void; onSelect: (evaluationId: string) => void;
  onDelete: (evaluationId: string) => void; onClear: () => void;
}) {
  const [search, setSearch] = useState('');
  const [confirmClear, setConfirmClear] = useState(false);
  return <section className="glass history" id="history" aria-labelledby="history-title" aria-busy={busy}>
    <div className="section-heading"><div><p className="eyebrow">Local history</p><h2 id="history-title">Evaluation history</h2></div>
      <form className="actions history-controls" onSubmit={event => { event.preventDefault(); onRefresh(search); }}>
        <input type="search" aria-label="Search past job postings" placeholder="Search past job postings" maxLength={1000} value={search} onChange={event => setSearch(event.target.value)} disabled={busy} />
        <button type="submit" disabled={busy}>Search</button>
        <button type="button" onClick={() => onRefresh()} disabled={busy}>Refresh</button>
        <button type="button" onClick={() => { setSearch(''); onRefresh(''); }} disabled={busy}>Reset</button>
        <button type="button" className="danger-button" onClick={() => setConfirmClear(true)} disabled={busy || (!history.length && !searching)}>Clear all</button>
      </form>
    </div>
    {confirmClear && <div className="history-confirm" role="alert">
      <p>Delete all saved job postings? This permanently deletes every Evaluation, including its Runs, snapshots, reports, and Generated Documents, even those hidden by this search. This cannot be undone.</p>
      <div className="actions"><button type="button" className="danger-button" disabled={busy} onClick={() => { setConfirmClear(false); onClear(); }}>Confirm clear all</button>
        <button type="button" disabled={busy} onClick={() => setConfirmClear(false)}>Cancel</button></div>
    </div>}
    {historyNotice && <p className="history-notice" role="status">{historyNotice}</p>}
    {history.length ? <ol className="history-list">{history.map(item => <li key={item.id}>
      <button type="button" className={selectedId === item.id ? 'history-entry selected' : 'history-entry'} onClick={() => onSelect(item.id)} disabled={busy} aria-pressed={selectedId === item.id}>
        <span className="history-title">{item.title || `Evaluation ${item.id}`}</span><span className={`status ${item.lifecycle}`}>{item.lifecycle}</span>
        <small>{new Date(item.createdAt).toLocaleString()}</small>
        {item.score !== null && item.recommendation && <span className="history-score">{item.score}/100 - {item.recommendation}</span>}
      </button>
      <button type="button" className="danger-button history-delete" aria-label={`Delete posting: ${item.title || `Evaluation ${item.id}`}`} disabled={busy} onClick={() => onDelete(item.id)}>
        <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7" /></svg>
      </button>
    </li>)}</ol> : !historyNotice && <p className="helper">{searching ? 'No saved job postings match your search.' : 'No Evaluations saved yet. Go back to start a new brief.'}</p>}
  </section>;
}

function HistoryApp({ onBack, onSelect, onDeleted, onDeleteBusy, historyRevision, workBusy, selectedId, status, postgresReady, checkDiagnostics }: {
  onBack: () => void; onSelect: (evaluationId: string) => void; workBusy: boolean; selectedId: string | null;
  onDeleted: (evaluationId: string | null) => void;
  onDeleteBusy: (busy: boolean) => void;
  historyRevision: number;
  status: ReactNode; postgresReady: boolean;
  checkDiagnostics: () => Promise<Diagnostic[]>;
}) {
  const desktop = isTauri();
  const [history, setHistory] = useState<EvaluationHistory[]>([]);
  const [historyNotice, setHistoryNotice] = useState('Loading local history...');
  const [busy, setBusy] = useState(true);
  const searchQuery = useRef('');
  const refreshVersion = useRef(0);

  async function refresh(search = searchQuery.current) {
    if (!desktop) {
      setHistoryNotice('Browser preview only. Open the desktop app to use local history.');
      setBusy(false);
      return;
    }
    searchQuery.current = search.trim();
    const version = ++refreshVersion.current;
    setBusy(true);
    try {
      const entries = await (searchQuery.current ? invoke<EvaluationHistory[]>('list_evaluations', { search: searchQuery.current }) : invoke<EvaluationHistory[]>('list_evaluations'));
      if (version !== refreshVersion.current) return;
      setHistory(entries);
      setHistoryNotice('');
      await checkDiagnostics().catch(() => {});
    } catch {
      if (version === refreshVersion.current) setHistoryNotice('Local history is unavailable. Check PostgreSQL and refresh.');
    } finally {
      if (version === refreshVersion.current) setBusy(false);
    }
  }

  async function remove(evaluationId: string | null) {
    if (busy || workBusy || !desktop) return;
    setBusy(true);
    onDeleteBusy(true);
    ++refreshVersion.current;
    try {
      if (evaluationId === null) await invoke('clear_evaluations');
      else await invoke('delete_evaluation', { evaluationId }).catch(error => {
        if (typeof error !== 'object' || error === null || error.code !== 'not_found') throw error;
      });
      setHistory(previous => evaluationId === null ? [] : previous.filter(item => item.id !== evaluationId));
      onDeleted(evaluationId);
      setHistoryNotice('');
      await refresh();
    } catch {
      setHistoryNotice('History could not be deleted. Check PostgreSQL and try again.');
    } finally { setBusy(false); onDeleteBusy(false); }
  }

  useEffect(() => {
    void refresh();
    if (!desktop) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        unlisten = await listen(HISTORY_CHANGED_EVENT, () => {
          void refresh();
        });
        if (disposed) unlisten();
      } catch { /* event bridge unavailable outside the desktop runtime */
      }
    })();
    return () => { disposed = true; unlisten?.(); };
  }, [desktop, historyRevision]);

  return <div className="shell">
    <header><button type="button" onClick={onBack}>Back to Evaluation</button>{status}<span className="badge">Local workspace - Local History</span></header>
    <main id="main" tabIndex={-1}>
    {workBusy && <p role="status">An operation is still running. Go back to view progress or cancel the active Run before opening another Evaluation.</p>}
    {!postgresReady && <p className="helper">History is off in this local session. Connect Postgres for future Evaluations; session work is not migrated.</p>}
    <HistoryPanel history={history} historyNotice={historyNotice} busy={busy || workBusy || !desktop} selectedId={selectedId} searching={!!searchQuery.current}
      onRefresh={search => void refresh(search)} onSelect={onSelect} onDelete={id => void remove(id)} onClear={() => void remove(null)} />
  </main></div>;
}

function RememberedQualificationsPanel({ initialSearch = '' }: { initialSearch?: string }) {
  const [qualifications, setQualifications] = useState<RememberedQualification[] | null>(null);
  const [busy, setBusy] = useState(true);
  const [notice, setNotice] = useState('Loading Remembered Qualifications...');
  const [expanded, setExpanded] = useState(!!initialSearch);
  const [search, setSearch] = useState(initialSearch);
  const visible = qualifications?.filter(item => item.normalizedStatement.toLowerCase().includes(search.trim().toLowerCase()));

  async function refresh() {
    setBusy(true);
    try {
      setQualifications(await invoke<RememberedQualification[]>('list_remembered_qualifications'));
      setNotice('');
    } catch {
      setNotice('Remembered Qualifications could not be loaded. Check PostgreSQL and refresh.');
    } finally { setBusy(false); }
  }

  useEffect(() => { void refresh(); }, []);

  async function remove(statement: string) {
    setBusy(true);
    try {
      await invoke('delete_remembered_qualification', { statement });
      setQualifications(previous => previous?.filter(item => item.normalizedStatement !== statement) ?? null);
      setNotice('Remembered Qualification removed. Subsequent Evaluations will no longer use it.');
    } catch {
      setNotice('Remembered Qualification could not be removed. Check PostgreSQL and try again.');
    } finally { setBusy(false); }
  }

  return <section className="glass qualifications-card" aria-label="Remembered Qualifications" aria-busy={busy}>
    <h2><button type="button" className="qualification-toggle" aria-expanded={expanded} aria-controls="saved-qualifications" onClick={() => setExpanded(!expanded)}>
      <span><span className="eyebrow">Your saved answers</span>Remembered Qualifications
        <span className="helper">{qualifications ? `${qualifications.length} saved · ${qualifications.filter(item => item.verdict === 'have').length} Have · ${qualifications.filter(item => item.verdict === 'partially_have').length} Partially have · ${qualifications.filter(item => item.verdict === 'have_not').length} Have not` : 'Saved answers for future evaluations'}</span>
      </span><span className="disclosure-arrow" aria-hidden="true">{expanded ? '−' : '+'}</span>
    </button></h2>
    <div className="section-heading"><span className="helper">{expanded ? 'Review or remove your saved answers.' : 'Click to browse and manage your qualifications.'}</span><button className="quiet-button" type="button" onClick={() => void refresh()} disabled={busy}>Refresh</button></div>
    {notice && <p role="status">{notice}</p>}
    <div id="saved-qualifications" hidden={!expanded}>{expanded && <>
    <p className="helper">These verdicts apply to future Evaluations. To change a verdict, confirm it again from an Evaluation.</p>
    {!!qualifications?.length && <label>Find a qualification<input type="search" autoFocus={!!initialSearch} value={search} placeholder="Search your saved answers" onChange={event => setSearch(event.target.value)} /></label>}
    {qualifications && (qualifications.length ? <ul className="criteria qualification-list">{visible?.map(item => <li className="criterion" key={item.normalizedStatement}>
      <p className="source-path">{item.normalizedStatement}</p>
      <div className="actions"><span className={`status ${item.verdict === 'have' ? 'ready' : 'missing'}`}>{verdictLabels[item.verdict]}</span><time className="helper" dateTime={item.updatedAt.slice(0, 10)}>{item.updatedAt.slice(0, 10)}</time>
        <button type="button" aria-label={`Remove ${item.normalizedStatement}`} disabled={busy} onClick={() => void remove(item.normalizedStatement)}>Remove</button></div>
    </li>)}</ul> : <p className="helper">No Remembered Qualifications saved yet.</p>)}
    {!!qualifications?.length && visible?.length === 0 && <p className="helper">No qualifications match your search.</p>}
    </>}</div>
  </section>;
}

function SettingsApp({ onBack, onChanged, workBusy, status, diagnostics, checkDiagnostics, qualificationSearch }: { onBack: () => void; onChanged: () => void; workBusy: boolean; status: ReactNode; diagnostics: Diagnostic[]; checkDiagnostics: () => Promise<Diagnostic[]>; qualificationSearch?: string }) {
  const [config, setConfig] = useState(defaults);
  const [decisionKey, setDecisionKey] = useState('');
  const [adminUser, setAdminUser] = useState('postgres');
  const [adminPassword, setAdminPassword] = useState('');
  const [savedConfig, setSavedConfig] = useState<Config | null>(null);
  const [snapshots, setSnapshots] = useState<SourceSnapshot[]>([]);
  const [busy, setBusy] = useState(true);
  const [notice, setNotice] = useState('Loading local setup...');
  const [layaWarning, setLayaWarning] = useState<string | null>(null);
  const [localEngine, setLocalEngine] = useState('Julia-1');
  const desktop = isTauri();

  function pickProvider(value: string) {
    // The community endpoint needs explicit stored-data consent before first
    // use; declining leaves the current Provider and endpoint untouched.
    if (value === 'laya' && config.decisionProvider !== 'laya')
      setLayaWarning(savedConfig?.decisionProvider === 'laya' ? savedConfig.decisionEndpoint || layaEndpoint : layaEndpoint);
    else {
      setDecisionKey('');
      setConfig(previous => ({ ...previous, decisionProvider: value,
        decisionEndpoint: value === previous.decisionProvider ? previous.decisionEndpoint
          : savedConfig?.decisionProvider === value ? savedConfig.decisionEndpoint
          : value === 'local' ? localEndpointDefault
          : isClefProvider(value) ? clefEndpointFor(value) : defaults.decisionEndpoint }));
    }
  }

  async function refresh() {
    await checkDiagnostics();
  }

  async function notifyHistoryChanged() {
    try {
      await emit(HISTORY_CHANGED_EVENT);
    } catch { /* history also refreshes when opened */
    }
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
        else if (loaded.defaults) setConfig(loaded.defaults);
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
    if (workBusy) return;
    if ((config.decisionProvider === 'laya' || isCommunityEndpoint(config.decisionEndpoint))
      && config.communityConsentEndpoint !== config.decisionEndpoint) {
      setLayaWarning(config.decisionEndpoint || layaEndpoint);
      return;
    }
    setBusy(true);
    try {
      if (decisionKey && config.decisionProvider !== 'local') {
        const secret = decisionKey;
        setDecisionKey('');
        const result = await invoke<Diagnostic>('save_decision_key', { provider: config.decisionProvider || 'jev', key: secret });
        if (result.status !== 'ready') { setNotice(result.message); return; }
      }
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
          if (saved.config) { onChanged(); await notifyHistoryChanged(); }
          else setNotice('Settings were saved, but the source boundary could not be reloaded. Review the paths and save again.');
        } catch { setNotice('Settings were saved, but the source boundary could not be reloaded. Restart jobFinder before processing.'); }
      }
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

  async function provision(event: FormEvent) {
    event.preventDefault();
    if (workBusy) return;
    const password = adminPassword;
    setAdminPassword('');
    setBusy(true);
    try {
      const result = await invoke<Diagnostic>('provision_database', { user: adminUser, password });
      setNotice(result.message);
      await refresh();
      if (result.status === 'ready') { onChanged(); await notifyHistoryChanged(); }
    } catch { setNotice('Database setup could not finish. Start PostgreSQL and retry the one-time administrator prompt.'); }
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

  function textField(key: Exclude<keyof Config, 'dbPort' | 'careerMaterialPaths' | 'schemaVersion' | 'passwordEnv' | 'communityConsentEndpoint'>, label: string, placeholder?: string) {
    return <label>{label}<input required={key !== 'workingDirectory'} value={config[key]} placeholder={placeholder}
      autoComplete="off" spellCheck={false}
      onChange={event => setConfig({ ...config, [key]: event.target.value })} /></label>;
  }

  return <div className="shell">
    <header><button type="button" onClick={onBack}>Back to Evaluation</button>{status}<span className="badge">Local workspace - Settings</span></header>
    <main id="main" tabIndex={-1}>
      {workBusy && <p role="status">An operation is still running. Go back to view progress or cancel the active Run before changing settings.</p>}
      <div className="layout">
        <div className="settings-main">
        <p className="helper">{sessionNote} Connecting Postgres starts history with future Evaluations; session work is not migrated.</p>
        {!storageReady(diagnostics) && <p className="helper">Connect Postgres to save and reuse Remembered Qualifications. Confirmations still recalculate the current session report.</p>}
        {desktop && savedConfig && <RememberedQualificationsPanel key={JSON.stringify(savedConfig)} initialSearch={qualificationSearch} />}
        <section className="glass setup" aria-labelledby="setup-title">
          <div className="setup-heading">
            <div className="setup-kicker"><p className="eyebrow">01 / Foundation</p><span className="badge setup-device">
              <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><rect x="4" y="3" width="16" height="12" rx="2" /><path d="M12 15v5M8 20h8" /></svg>On this device
            </span></div>
            <h2 id="setup-title">Make yourself at home</h2>
            <p className="setup-intro">Choose your read-only sources and the engine used for Evaluations.</p>
          </div>
          <form className="setup-form" onSubmit={save}>
            <fieldset className="setup-group" disabled={busy || workBusy || !desktop}><legend>
              <span className="setup-group-icon" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><path d="M3 7V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Zm0 2h18" /></svg></span>Local directories
            </legend>
              <div className="field-block"><div className="field-label-row"><label className="field-name" htmlFor="repository-field">General information repository</label><span className="field-help"><button type="button" className="help-dot" aria-label="What is the General information repository?" aria-describedby="repository-help">?</button><span className="help-popup" role="tooltip" id="repository-help">Read-only source boundary: the app may only read files inside this folder plus the career-material files listed below. No Obsidian vault? Point it at any existing folder, e.g. the folder holding your CVs, and list your files below; only those files are evaluated.</span></span></div><input id="repository-field" className="setup-path" required value={config.repository} placeholder={'C:\\Users\\you\\Career'}
                autoComplete="off" spellCheck={false}
                aria-describedby="repository-help"
                onChange={event => setConfig({ ...config, repository: event.target.value })} /></div>
              <label>Career-material files<textarea className="setup-path" aria-describedby="career-material-help" value={config.careerMaterialPaths.join('\n')} placeholder={'C:\\Users\\you\\CV.md\nC:\\Users\\you\\portfolio.pdf'}
                autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, careerMaterialPaths: event.target.value.split(/\r?\n/).map(path => path.trim()).filter(Boolean) })} /></label>
              <p className="helper" id="career-material-help">One absolute, existing file per line. The saved repository and exact files form the read-only source boundary. They must stay outside the writable working and app-data directories.</p>
            </fieldset>
            <fieldset className="setup-group" disabled={busy || workBusy || !desktop}><legend>
              <span className="setup-group-icon" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><rect x="6" y="6" width="12" height="12" rx="3" /><path d="M9 2v4m6-4v4M9 18v4m6-4v4M2 9h4m-4 6h4m12-6h4m-4 6h4" /><rect x="10" y="10" width="4" height="4" rx="1" /></svg></span>Decision engine
            </legend>
              <label>Decision-engine provider<span className="setup-select"><select aria-label="Decision-engine provider" aria-describedby="decision-privacy" value={config.decisionProvider || 'jev'}
                onChange={event => pickProvider(event.target.value)}>
                <option value="clef-flash">clef-flash (free-tier hosted)</option>
                <option value="clef-omni">clef-omni (free-tier hosted, larger)</option>
                <option value="jev">jev (paid legacy)</option>
                <option value="laya">laya (community)</option>
                <option value="local">Julia-1 / kev-0.8B (local sidecar, offline)</option>
              </select><svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="m6 9 6 6 6-6" /></svg></span></label>
              <p className="helper setup-privacy" id="decision-privacy">{privacyFor(config.decisionProvider)}</p>
              {layaWarning && <div className="history-confirm" role="alertdialog" aria-label="Community endpoint warning">
                <p>Community endpoint: selected career text and retrieved saved statements leave the device to the community Provider, rate-limited per IP; requests may be stored. Avoid sensitive Career Materials. Use the community endpoint?</p>
                <p>Recipient: {layaWarning}</p>
                <div className="actions"><button type="button" className="primary" onClick={() => { setLayaWarning(null); setDecisionKey(''); setConfig({ ...config, decisionProvider: 'laya', decisionEndpoint: layaWarning, communityConsentEndpoint: layaWarning }); }}>Accept and use community</button>
                  <button type="button" onClick={() => setLayaWarning(null)}>Not now</button></div>
              </div>}
              {config.decisionProvider === 'local' && <>
                <label>Local engine setup<span className="setup-select"><select value={localEngine} onChange={event => setLocalEngine(event.target.value)}>
                  <option value="Julia-1">Julia-1</option><option value="Kev-0.8B">kev-0.8B</option>
                </select><svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="m6 9 6 6 6-6" /></svg></span></label>
                <p className="helper">Download llama.cpp b11513 and ggml-org/{localEngine}-GGUF, {localEngine}-Q8_0.gguf. This build supports the native SystemOne API; a chat-only model cannot serve it. Start: <code>{`llama-server -m ${localEngine}-Q8_0.gguf --alias ${localEngine}-Q8_0 --host 127.0.0.1 --port 8080 -np 1 -c 8192 -b 8192 -ub 8192 --offline`}</code>. Keep the endpoint at {localEndpointDefault}. Restart the sidecar with the chosen weights, then Save &amp; check setup. This selector only changes setup instructions, not the running server; Runs record its returned model. Downloads, trade-offs and offline verification are documented in docs/local-sidecar.md. After downloading, no key or network is needed.</p>
              </>}
              {isClefProvider(config.decisionProvider) && <p className="helper">Replace ACCOUNT_ID in the endpoint with your Cloudflare account ID before saving and checking setup.</p>}
              <label>Decision-engine endpoint<input className="setup-path" value={config.decisionEndpoint ?? ''} placeholder={config.decisionProvider === 'local' ? localEndpointDefault : isClefProvider(config.decisionProvider) ? clefEndpointFor(config.decisionProvider) : defaults.decisionEndpoint}
                autoComplete="off" spellCheck={false}
                onChange={event => setConfig({ ...config, decisionEndpoint: event.target.value, communityConsentEndpoint: null })} /></label>
              <label>Decision-engine key<input type="password" aria-describedby="setup-security" disabled={config.decisionProvider === 'local'} autoComplete="new-password" value={decisionKey} onChange={event => setDecisionKey(event.target.value)} placeholder={config.decisionProvider === 'local' ? 'No key needed for the local sidecar' : 'Leave blank to keep the saved key'} /></label>
              <p className="helper setup-security" id="setup-security"><svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><path d="M12 3 4 6v6c0 5 8 9 8 9s8-4 8-9V6l-8-3Z" /><path d="m8.5 12 2.5 2.5 4.5-5" /></svg><span>Secrets are stored in your OS credential manager. The working directory and database settings have automatic defaults.</span></p>
            </fieldset>
            <details className="setup-advanced"><summary>Advanced local settings<span className="helper">Optional</span></summary>
            <fieldset disabled={busy || workBusy || !desktop}><legend>Local PostgreSQL</legend>
              {textField('workingDirectory', 'OpenCode working directory', 'Automatic app-data directory')}
              <div className="fields">{textField('dbHost', 'Host', '127.0.0.1')}
                <label>Port<input type="number" required min="1" max="65535" value={config.dbPort} onChange={event => setConfig({ ...config, dbPort: Number(event.target.value) })} /></label>
                {textField('dbName', 'Database')}{textField('dbUser', 'User')}
              </div>
              <p className="helper">Only loopback PostgreSQL is supported. Setup creates a dedicated role and database; embedded migrations apply automatically.</p>
            </fieldset>
            </details>
            <div className="actions setup-actions"><button className="primary" disabled={busy || workBusy || !desktop} type="submit">Save & check setup</button><span className="helper">Nonsecret settings only</span></div>
          </form>
          {savedConfig && diagnostics.some(item => item.id === 'postgres' && item.status !== 'ready') && <form onSubmit={provision}>
            <fieldset disabled={busy || workBusy || !desktop}><legend>One-time PostgreSQL setup</legend>
              <p className="helper">Install and start PostgreSQL first. Authorize creation of the application role and database using a local superuser. This password is used once and never saved.</p>
              <label>PostgreSQL administrator<input required autoComplete="username" value={adminUser} onChange={event => setAdminUser(event.target.value)} /></label>
              <label>Administrator password<input type="password" autoComplete="off" value={adminPassword} onChange={event => setAdminPassword(event.target.value)} /></label>
              <button type="submit">Create local database</button>
            </fieldset>
          </form>}
          <p className="notice" role="status">{notice}</p>
        </section>
        </div>
         <aside className="rail">
           {savedConfig && <section className="glass sources" aria-labelledby="sources-title" aria-busy={busy}>
            <p className="eyebrow">02 / Sources</p><h2 id="sources-title">Saved source boundary</h2>
            <p className="source-path"><strong>General information repository</strong><span>{savedConfig.repository}</span></p>
            <h3>Explicit career materials</h3>
            {savedConfig.careerMaterialPaths.length ? <ul className="source-list">{savedConfig.careerMaterialPaths.map(path => <li key={path}>{path}</li>)}</ul> : <p className="helper">No explicit career-material files saved.</p>}
            <button type="button" onClick={() => void checkSources()} disabled={busy || !desktop || savedConfig.careerMaterialPaths.length === 0}>Check selected sources</button>
            {snapshots.length > 0 && <ul className="snapshot-list">{snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul>}
            <p className="helper">Checking reads exact bytes without changing source files. Starting an Evaluation freezes these snapshots with your posting below.</p>
          </section>}
          <section className="glass checks" aria-labelledby="checks-title" aria-busy={busy}>
            <p className="eyebrow">03 / Readiness</p><h2 id="checks-title">A clear starting point</h2>
            <p className="helper">Checks run on launch, after saving, and when you return. Unavailable checks recheck automatically while the window is visible.</p>
            <ul className="diagnostics">{diagnostics.map(item => <li key={item.id}>
              <div className="diagnostic-heading"><h3>{({ configuration: 'Configuration', jev: 'Jev / TypeSafe', 'clef-flash': 'clef-flash (free-tier hosted)', 'clef-omni': 'clef-omni (free-tier hosted, larger)', laya: 'Laya (community)', local: 'Local sidecar', opencode: 'OpenCode', postgres: 'PostgreSQL', migrations: 'Migrations' } as Record<string, string>)[item.id] ?? item.id}</h3><span className={`status ${item.status}`}>{item.status}</span></div>
              <p>{item.message}</p>
            </li>)}</ul>
            <button type="button" onClick={() => void check()} disabled={busy || !desktop}>{busy ? 'Checking...' : 'Check saved settings'}</button>
          </section>
        </aside>
      </div>
    </main>
    <footer>jobFinder®<span>Windows-first - Read-only sources</span></footer>
  </div>;
}

function RequirementFilterPanel({ filter }: { filter: RequirementFilter }) {
  const included = filter.items.filter(item => item.included);
  const excluded = filter.items.filter(item => !item.included);
  const list = (items: RequirementFilter['items']) => <ul className="criteria">{items.map(item => <li className="criterion" key={item.requirement.id}>
    {item.requirement.heading && <small>{item.requirement.heading}</small>}
    <p>{item.requirement.text}</p><p className="helper">{item.reason}</p>
  </li>)}</ul>;
  return <div className="filter-detail-body">
    <p className="helper">Local filter: {filter.algorithm}. Jev classifies the retained items; only required or preferred qualifications are compared with your frozen career materials. Responsibilities are not scored. Missing CV keywords do not remove a requirement.</p>
    {filter.truncated && <p role="alert">Only the first 2,048 posting segments were inspected. Shorten the posting to evaluate the remaining text.</p>}
    {included.length ? list(included) : <p>No CV-relevant requirements retained. This cannot produce a meaningful match score.</p>}
    {excluded.length > 0 && <details><summary>Excluded items and reasons ({excluded.length})</summary>{list(excluded)}</details>}
  </div>;
}

function RequirementFilterSummary({ filter }: { filter: RequirementFilter }) {
  const [expanded, setExpanded] = useState(false);
  const detailsId = useId();
  const included = filter.items.filter(item => item.included).length;
  const excluded = filter.items.filter(item => !item.included).length;
  return <section className="filter-summary" aria-label="Requirement filter">
    <div className="section-heading"><div><h3>Requirement selection</h3>
    <p className="helper">{included} retained · {excluded} excluded</p></div>
    <button type="button" className="quiet-button" aria-expanded={expanded} aria-controls={detailsId} onClick={() => setExpanded(!expanded)}>{expanded ? 'Hide filter details' : 'View filter details'}</button></div>
    {filter.truncated && <p role="alert">This posting exceeded the filter limit. Review the details before relying on the result.</p>}
    <div id={detailsId} hidden={!expanded}>{expanded && <RequirementFilterPanel filter={filter} />}</div>
  </section>;
}

function parseRequirementFilter(diagnostic: RunDiagnostic): RequirementFilter | null {
  try {
    const filter: RequirementFilter = JSON.parse(new TextDecoder().decode(new Uint8Array(diagnostic.content)));
    if (typeof filter.algorithm !== 'string' || typeof filter.truncated !== 'boolean' || !Array.isArray(filter.items)
      || !filter.items.every(item => typeof item?.included === 'boolean' && typeof item.reason === 'string'
        && typeof item.requirement?.id === 'string' && typeof item.requirement.text === 'string' && typeof item.requirement.heading === 'string')) {
      throw new Error('Invalid filter');
    }
    return filter;
  } catch {
    return null;
  }
}

function SavedRequirementFilter({ diagnostic }: { diagnostic: RunDiagnostic }) {
  const filter = parseRequirementFilter(diagnostic);
  if (!filter) return <p className="helper">The saved requirement filter could not be displayed.</p>;
  return <RequirementFilterSummary filter={filter} />;
}

function RunTechnicalDetails({ run }: { run: Run }) {
  const [expanded, setExpanded] = useState(false);
  return <details className="technical-details" onToggle={event => setExpanded(event.currentTarget.open)}>
    <summary>Technical details</summary>
    {expanded && <>
      <dl className="run-metadata"><div><dt>Provider</dt><dd>{run.provider ?? 'jev'}</dd></div><div><dt>Endpoint</dt><dd>{run.endpoint ?? 'https://api.typesafe.ai/v1/systemone'}</dd></div><div><dt>Model</dt><dd>{run.model}</dd></div><div><dt>Method</dt><dd>{run.effort}</dd></div></dl>
      <p className="helper">{privacyFor(run.provider ?? 'jev')}</p>
      {run.diagnostics?.filter(diagnostic => diagnostic.kind !== 'requirement_filter').map(diagnostic => <div key={diagnostic.position}>
        <h4>{diagnostic.kind}</h4><pre tabIndex={0} aria-label={`${diagnostic.kind} diagnostic`}>{new TextDecoder().decode(new Uint8Array(diagnostic.content))}</pre>
      </div>)}
    </>}
  </details>;
}

function EvaluationApp() {
  const [reportScreen, setReportScreen] = useState<'review' | 'breakdown' | 'evidence'>('review');
  const [selectedCriterion, setSelectedCriterion] = useState(0);
  const [page, setPage] = useState<'evaluation' | 'history' | 'settings'>(() =>
    window.location.hash.startsWith('#/settings') ? 'settings' : window.location.hash.startsWith('#/history') ? 'history' : 'evaluation');
  const [qualificationSearch, setQualificationSearch] = useState('');
  const [savedConfig, setSavedConfig] = useState<Config | null>(null);
  const [diagnostics, setDiagnostics] = useState<Diagnostic[]>([]);
  const [busy, setBusy] = useState(true);
  const [posting, setPosting] = useState('');
  const [runEvents, setRunEvents] = useState<RunEvent[]>([]);
  const [evaluation, setEvaluation] = useState<Evaluation | null>(null);
  const [confirmations, setConfirmations] = useState<Record<number, Verdict>>({});
  const [recalculateBusy, setRecalculateBusy] = useState(false);
  const selectionVersion = useRef(0);
  const diagnosticsVersion = useRef(0);
  const pendingDiagnostics = useRef<{ version: number; request: Promise<Diagnostic[]> } | null>(null);
  const [evalBusy, setEvalBusy] = useState(false);
  const [evalNotice, setEvalNotice] = useState('');
  const [documentBusy, setDocumentBusy] = useState(false);
  const [documentGenerating, setDocumentGenerating] = useState(false);
  const [historyDeleteBusy, setHistoryDeleteBusy] = useState(false);
  const historyDeletion = useRef(false);
  const [historyRevision, setHistoryRevision] = useState(0);
  const [documentNotice, setDocumentNotice] = useState('');
  const [replaceKinds, setReplaceKinds] = useState<GeneratedDocument['kind'][]>([]);
  const [documentDrafts, setDocumentDrafts] = useState<Record<string, string>>({});
  const [directResult, setDirectResult] = useState<{ posting: string; documents: DirectDocument[] } | null>(null);
  const [directDrafts, setDirectDrafts] = useState<Record<string, string>>({});
  const [directRequestPosting, setDirectRequestPosting] = useState('');
  const [directBusy, setDirectBusy] = useState(false);
  const [directNotice, setDirectNotice] = useState('');
  const workBusy = evalBusy || documentBusy || recalculateBusy || historyDeleteBusy || directBusy;
  const desktop = isTauri();

  function updateDiagnostics(checks: Diagnostic[]) {
    setDiagnostics(checks);
    if (checks.some(item => item.id === 'opencode' && item.status === 'ready')) {
      setDocumentNotice(previous => previous === opencodeUnavailableNotice ? '' : previous);
    }
    if (storageReady(checks)) {
      setEvaluation(previous => isSessionEvaluation(previous) ? null : previous);
    }
  }

  async function refreshDiagnostics() {
    const version = selectionVersion.current;
    const check = ++diagnosticsVersion.current;
    const request = pendingDiagnostics.current?.version === version
      ? pendingDiagnostics.current.request : invoke<Diagnostic[]>('run_diagnostics');
    pendingDiagnostics.current = { version, request };
    try {
      const checks = await request;
      // An older check must not invalidate an Evaluation started while it was pending.
      if (version === selectionVersion.current && check === diagnosticsVersion.current) updateDiagnostics(checks);
      return checks;
    } catch (error) {
      if (version === selectionVersion.current && check === diagnosticsVersion.current) setDiagnostics(['postgres', 'opencode', 'jev'].map(id => ({ id, status: 'unavailable', message: 'Checks could not complete. Open Settings and retry.' })));
      throw error;
    } finally {
      if (pendingDiagnostics.current?.request === request) pendingDiagnostics.current = null;
    }
  }

  function clearExpiredEvaluation(error: unknown) {
    if (typeof error !== 'object' || error === null || !('code' in error) || error.code !== 'not_found') return false;
    selectionVersion.current++;
    setEvaluation(null);
    setConfirmations({});
    setEvalNotice('This Evaluation is no longer available. Start a new Evaluation; session work is not migrated when Postgres connects.');
    return true;
  }

  async function notifyHistoryChanged() {
    try {
      await emit(HISTORY_CHANGED_EVENT);
    } catch { /* history also refreshes when opened */
    }
  }

  async function loadSavedConfig() {
    try {
      const loaded = await invoke<Loaded>('load_config');
      if (loaded.config) setSavedConfig(loaded.config);
      else setSavedConfig(null);
    } catch {
      setEvalNotice('Saved settings could not be loaded. Open Settings and check access to the app configuration folder.');
    }
  }

  function settingsChanged() {
    selectionVersion.current++;
    setConfirmations({});
    setEvaluation(null); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]);
    setDirectResult(null); setDirectDrafts({}); setDirectNotice('');
    setRunEvents([]);
    setEvalNotice('Settings updated.');
    void loadSavedConfig();
  }

  function openQualifications(statement: string) {
    setQualificationSearch(statement.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim());
    setPage('settings');
  }

  useEffect(() => {
    document.getElementById('main')?.focus();
  }, [page]);

  useEffect(() => {
    if (!desktop) {
      setEvalNotice('Browser preview only. Open the desktop app to run Evaluations.');
      setBusy(false);
      return;
    }
    async function load() {
      await loadSavedConfig();
      await refreshDiagnostics().catch(() => {});
      setBusy(false);
    }
    void load();
  }, [desktop]);

  useEffect(() => {
    if (!desktop || busy || workBusy) return;
    const check = () => {
      if (document.visibilityState !== 'hidden') void refreshDiagnostics().catch(() => {});
    };
    const retry = diagnostics.some(item => ['jev', 'clef-flash', 'clef-omni', 'laya', 'local', 'decision-engine'].includes(item.id) && item.status === 'unavailable')
      ? window.setTimeout(check, 60_000) : undefined;
    window.addEventListener('focus', check);
    window.addEventListener('online', check);
    document.addEventListener('visibilitychange', check);
    return () => {
      window.clearTimeout(retry);
      window.removeEventListener('focus', check);
      window.removeEventListener('online', check);
      document.removeEventListener('visibilitychange', check);
    };
  }, [desktop, busy, workBusy, diagnostics]);

  useEffect(() => {
    if (!desktop) return;
    let unlistenOpen: (() => void) | undefined;
    let disposed = false;
    (async () => {
      try {
        unlistenOpen = await listen<{ evaluation_id: string }>(OPEN_EVALUATION_EVENT, event => {
          void selectEvaluation(event.payload.evaluation_id);
        });
        if (disposed) unlistenOpen();
      } catch { /* event bridge unavailable outside the desktop runtime */
      }
    })();
    return () => { disposed = true; unlistenOpen?.(); };
  }, [desktop]);

  async function runEvaluation(command: 'start_evaluation' | 'retry_evaluation', arguments_: Record<string, unknown>) {
    selectionVersion.current++;
    setConfirmations({});
    setEvalBusy(true);
    setRunEvents([]);
    setEvalNotice('Evaluation running. Comparing this posting with your saved sources.');
    try {
      const onEvent = new Channel<RunEvent>((event) => setRunEvents(previous => [...previous, event]));
      const result = await invoke<Evaluation>(command, { ...arguments_, timeout_ms: null, on_event: onEvent });
      setEvaluation(result);
      setReportScreen('review');
      setSelectedCriterion(0);
      void refreshDiagnostics().catch(() => {});
      await notifyHistoryChanged();
      const latestRun = result.runs.at(-1);
      setEvalNotice(latestRun?.lifecycle === 'completed' && result.acceptedReport
        ? `Evaluation ${result.lifecycle}. Report accepted with score ${result.acceptedReport.score}/100.`
        : `Run ${latestRun?.lifecycle ?? result.lifecycle}. No report was accepted; ${result.lifecycle === 'cancelled' ? '' : 'check the decision engine in Settings and '}review the Run lifecycle.`);
    } catch (error) {
      if (!clearExpiredEvaluation(error)) setEvalNotice('The Evaluation could not complete. Check the source boundary and decision-engine readiness in Settings, then retry.');
      void refreshDiagnostics().catch(() => {});
    } finally { setEvalBusy(false); }
  }

  async function startEvaluation() {
    if (!savedConfig || !posting.trim()) return;
    setEvaluation(null); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]);
    setDirectResult(null); setDirectDrafts({}); setDirectNotice('');
    await runEvaluation('start_evaluation', { posting, paths: savedConfig.careerMaterialPaths });
  }

  async function retryEvaluation(priorRun = evaluation?.runs.at(-1)) {
    if (!evaluation || !priorRun) return;
    await runEvaluation('retry_evaluation', { evaluation_id: evaluation.id, prior_run_id: priorRun.id });
  }

  async function cancelEvaluation() {
    setEvalNotice('Cancelling the active Run...');
    try { await invoke('cancel_active_evaluation'); }
    catch { setEvalNotice('Cancellation could not be requested. Wait for the current terminal outcome, then retry.'); }
  }

  async function selectEvaluation(evaluationId: string) {
    if (historyDeletion.current) return;
    const version = ++selectionVersion.current;
    setConfirmations({});
    setEvalBusy(true);
    setRunEvents([]);
    setDocumentDrafts({});
    setDocumentNotice('');
    setReplaceKinds([]);
    setEvalNotice('Loading the selected Evaluation from local history...');
    try {
      const selected = await invoke<Evaluation>('load_evaluation', { evaluation_id: evaluationId });
      if (version !== selectionVersion.current) return;
      setEvaluation(selected);
      setReportScreen('review');
      setSelectedCriterion(0);
      setPosting(selected.posting);
      setEvalNotice(`Evaluation ${selected.lifecycle}. Its frozen inputs, Runs, and accepted report are shown below.`);
    } catch {
      if (version === selectionVersion.current) setEvalNotice('This Evaluation could not be loaded. Refresh local history and try again.');
    } finally { if (version === selectionVersion.current) setEvalBusy(false); }
  }

  async function recalculate() {
    if (!evaluation?.reportRunId || !Object.keys(confirmations).length || recalculateBusy) return;
    const version = selectionVersion.current;
    setRecalculateBusy(true);
    setEvalNotice('Recalculating from your confirmations...');
    try {
      const result = await invoke<Evaluation>('recalculate_evaluation', {
        evaluation_id: evaluation.id, prior_run_id: evaluation.reportRunId,
        confirmations: Object.entries(confirmations).map(([index, verdict]) => ({ criterionIndex: Number(index), verdict })),
      });
      if (version === selectionVersion.current) {
        setEvaluation(result);
        setConfirmations({});
        setEvalNotice(`Recalculated in Run ${result.reportRunId}. ${isSessionEvaluation(result) ? 'Session only; qualifications are not remembered.' : 'Your qualifications are remembered.'}`);
      }
      await notifyHistoryChanged();
    } catch (error) {
      if (version === selectionVersion.current) {
        if (!clearExpiredEvaluation(error)) setEvalNotice('Recalculation could not be saved. Your pending choices remain; retry or reload if the report changed.');
        void refreshDiagnostics().catch(() => {});
      }
    } finally { setRecalculateBusy(false); }
  }

  function confirmationControls(item: string, heading: string, suggestion?: Criterion['suggestion']) {
    const title = item;
    const index = evaluation!.acceptedReport!.criteria.findIndex(criterion => criterion.title === title);
    const pending = confirmations[index];
    const disabled = index < 0 || !desktop || !evaluation?.reportRunId || busy || workBusy;
    return <div className="choices" role="group" aria-label={`${heading}: ${item}`}>
      {suggestion ? <button type="button" aria-pressed={pending === suggestion.verdict} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: suggestion.verdict }))}>Confirm: {confirmationLabels[suggestion.verdict]}</button> : <>
        <button type="button" aria-pressed={pending === 'have'} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: 'have' }))}>I have this</button>
        <button type="button" aria-pressed={pending === 'partially_have'} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: 'partially_have' }))}>I partially have this</button>
        <button type="button" aria-label="I don't have this" aria-pressed={pending === 'have_not'} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: 'have_not' }))}>I don’t have this</button>
      </>}
      {pending && <><span className="helper">Pending: {confirmationLabels[pending]}</span>
        <button type="button" disabled={disabled} onClick={() => setConfirmations(previous => { const { [index]: _, ...remaining } = previous; return remaining; })}>Undo</button></>}
      {index < 0 && <span className="helper">Informational notice; no qualification to confirm.</span>}
    </div>;
  }

  const documentName = (kind: GeneratedDocument['kind']) => kind === 'cv' ? 'CV' : 'cover letter';

  async function generateDocuments(kinds: GeneratedDocument['kind'][], replaceExisting = false) {
    if (!evaluation) return;
    setDocumentBusy(true);
    setDocumentGenerating(true);
    setDocumentNotice(replaceExisting ? 'Replacing generated content from frozen snapshots...' : 'Generating from frozen snapshots...');
    try {
      const documents = await invoke<GeneratedDocument[]>('generate_documents', { request: { evaluationId: evaluation.id, kinds, replaceExisting } });      setEvaluation(previous => previous?.id === evaluation.id ? {
        ...previous,
        documents: [...previous.documents.filter(document => !documents.some(saved => saved.kind === document.kind)), ...documents],
      } : previous);
      setDocumentDrafts(previous => {
        const remaining = { ...previous };
        documents.forEach(document => delete remaining[document.id]);
        return remaining;
      });
      setReplaceKinds([]);
      setDocumentNotice('Generated Documents saved. Original generated versions are retained with each editable document.');
    } catch (error) {
      if (typeof error === 'object' && error !== null && 'code' in error && error.code === 'opencode_unavailable') {
        setReplaceKinds([]);
        setDocumentNotice(opencodeUnavailableNotice);
        void refreshDiagnostics().catch(() => {});
      } else if (typeof error === 'object' && error !== null && 'code' in error && error.code === 'provider_error') {
        setReplaceKinds([]);
        setDocumentNotice('The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry; existing documents and edits are preserved.');
        void refreshDiagnostics().catch(() => {});
      } else if (typeof error === 'object' && error !== null && 'code' in error && error.code === 'cancelled') {
        setReplaceKinds([]);
        setDocumentNotice('Document generation cancelled. Existing content remains unchanged.');
      } else if (!replaceExisting) {
        setReplaceKinds(kinds);
        setDocumentNotice('Existing generated content is protected. Choose Replace only to explicitly replace saved edits.');
      } else setDocumentNotice('Generated Documents could not be replaced. Existing content remains unchanged.');
    } finally { setDocumentBusy(false); setDocumentGenerating(false); }
  }

  async function cancelDocuments() {
    setDocumentNotice('Cancelling document generation...');
    try { await invoke('cancel_active_evaluation'); }
    catch { setDocumentNotice('Cancellation could not be requested. Wait for the current terminal outcome, then retry.'); }
  }

  async function generateDirectDocuments(kinds: DirectDocument['kind'][]) {
    if (!savedConfig || !posting.trim() || directBusy) return;
    setDirectBusy(true);
    setDirectRequestPosting(posting);
    setDirectNotice('Tailoring documents from the posting and your career materials...');
    try {
      const documents = await invoke<DirectDocument[]>('generate_documents_direct', {
        request: { posting, paths: savedConfig.careerMaterialPaths, kinds },
      });
      setDirectResult({ posting, documents });
      setDirectDrafts({});
      setDirectNotice('Tailored drafts ready. They are not saved; copy or print them now. Run an Evaluation to save versioned documents.');
    } catch (error) {
      if (typeof error === 'object' && error !== null && 'code' in error && error.code === 'opencode_unavailable') {
        setDirectNotice(opencodeUnavailableNotice);
        void refreshDiagnostics().catch(() => {});
      } else if (typeof error === 'object' && error !== null && 'code' in error && error.code === 'provider_error') {
        setDirectNotice('The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry.');
        void refreshDiagnostics().catch(() => {});
      } else if (typeof error === 'object' && error !== null && 'code' in error && error.code === 'cancelled') {
        setDirectNotice('Document tailoring cancelled. No drafts were created.');
      } else {
        setDirectNotice('Tailored documents could not be generated. Check OpenCode readiness and the source boundary in Settings, then retry.');
      }
    } finally { setDirectBusy(false); }
  }

  async function cancelDirectDocuments() {
    setDirectNotice('Cancelling document tailoring...');
    try { await invoke('cancel_active_evaluation'); }
    catch { setDirectNotice('Cancellation could not be requested. Wait for the current terminal outcome, then retry.'); }
  }

  async function copyDirectDocument(document: DirectDocument) {
    try {
      await navigator.clipboard.writeText(directDrafts[document.kind] ?? document.content);
      setDirectNotice(`${documentName(document.kind)} copied.`);
    } catch { setDirectNotice(`${documentName(document.kind)} could not be copied. Select the text and copy it manually.`); }
  }

  async function saveDocument(document: GeneratedDocument) {
    if (!evaluation) return;
    const content = documentDrafts[document.id] ?? document.content;
    setDocumentBusy(true);
    try {
      const saved = await invoke<GeneratedDocument>('save_generated_document', { evaluationId: evaluation.id, documentId: document.id, content });
      setEvaluation(previous => previous?.id === evaluation.id ? { ...previous, documents: previous.documents.map(item => item.id === saved.id ? saved : item) } : previous);
      setDocumentDrafts(previous => { const { [document.id]: _, ...remaining } = previous; return remaining; });
      setDocumentNotice(`${documentName(document.kind)} edits saved.`);
    } catch { setDocumentNotice(`${documentName(document.kind)} edits could not be saved. The local draft remains available.`); }
    finally { setDocumentBusy(false); }
  }

  async function copyDocument(document: GeneratedDocument) {
    try {
      await navigator.clipboard.writeText(documentDrafts[document.id] ?? document.content);
      setDocumentNotice(`${documentName(document.kind)} copied.`);
    } catch { setDocumentNotice(`${documentName(document.kind)} could not be copied. Select the text and copy it manually.`); }
  }

  function printCv() {
    try {
      window.print();
      setDocumentNotice('Choose Microsoft Print to PDF in the print dialog to save your CV. Unsaved edits are included; use Save CV to keep them in jobFinder.');
    } catch {
      setDocumentNotice('The print dialog could not open. Your CV is still available; try Print / Save as PDF again.');
    }
  }

  function printDirectCv() {
    try {
      window.print();
      setDirectNotice('Choose Microsoft Print to PDF in the print dialog to save your CV. These drafts are not saved in jobFinder; copy or print them now.');
    } catch {
      setDirectNotice('The print dialog could not open. Your tailored CV is still available; try Print / Save as PDF again.');
    }
  }

   const engineReady = diagnostics.some(item => ['jev', 'clef-flash', 'clef-omni', 'laya', 'decision-engine', 'local'].includes(item.id) && item.status === 'ready');
   const opencodeReady = diagnostics.some(item => item.id === 'opencode' && item.status === 'ready');
   const billingSwitch = diagnostics.find(item => ['jev', 'clef-flash', 'clef-omni', 'decision-engine'].includes(item.id) && item.status === 'unavailable' && /402|payment required|billing/i.test(item.message));
   const billingNotice = billingSwitch && <p className="notice" role="status">{billingSwitch.message} <button type="button" onClick={() => setPage('settings')}>Go to Settings to switch provider</button></p>;
   const postgresReady = storageReady(diagnostics);
   const sessionOnly = evaluation ? isSessionEvaluation(evaluation) : !postgresReady;
   const documentGate = !diagnostics.some(item => item.id === 'opencode' && item.status === 'ready') ? 'Connect OpenCode to generate documents'
     : !postgresReady || sessionOnly ? 'Connect Postgres and start a new Evaluation to save Generated Documents' : '';
   const canStart = !busy && !workBusy && desktop && engineReady && !!savedConfig && !!posting.trim() && savedConfig.careerMaterialPaths.length > 0;
   const directGate = !desktop ? 'Open the desktop app to tailor documents'
    : !opencodeReady ? 'Connect OpenCode to tailor documents'
    : !savedConfig || savedConfig.careerMaterialPaths.length === 0 ? 'Open Settings to configure your career materials first'
    : !posting.trim() ? 'Paste the job posting above first' : '';
  const directDocuments = <section className="generated-documents direct-documents" aria-label="Tailored documents"><h3>Tailor a CV / cover letter — no evaluation needed</h3>
      {directGate && <p className="helper" id="direct-document-gate">{directGate}.</p>}
      <div className="actions" title={directGate}>
        <button type="button" aria-describedby={directGate ? 'direct-document-gate' : undefined} title={directGate} onClick={() => void generateDirectDocuments(['cv'])} disabled={!!directGate || workBusy}>Generate tailored CV</button>
        <button type="button" title={directGate} onClick={() => void generateDirectDocuments(['cover_letter'])} disabled={!!directGate || workBusy}>Generate tailored cover letter</button>
        <button type="button" title={directGate} onClick={() => void generateDirectDocuments(['cv', 'cover_letter'])} disabled={!!directGate || workBusy}>Generate tailored both</button>
        {directBusy && <button type="button" onClick={() => void cancelDirectDocuments()} disabled={!desktop}>Cancel tailoring</button>}
      </div>
      {directRequestPosting === posting && directNotice && <p className="helper" role="status">{directNotice}</p>}
      {directResult?.posting === posting && directResult.documents.map(document => {
        const draft = directDrafts[document.kind] ?? document.content;
        const label = documentName(document.kind);
        return <section className={`generated-document${document.kind === 'cv' ? ' cv-workspace' : ''}`} key={document.kind}><div><label>{label}<textarea aria-label={`Tailored ${label}`} value={draft} onChange={event => setDirectDrafts(previous => ({ ...previous, [document.kind]: event.target.value }))} /></label>
          <div className="actions"><button type="button" onClick={() => void copyDirectDocument(document)}>Copy {label}</button>
            {document.kind === 'cv' && <button type="button" className="primary" onClick={printDirectCv} disabled={workBusy || !draft.trim()}>Print / Save as PDF</button>}</div></div>
          {document.kind === 'cv' && <CvPreview markdown={draft} />}
        </section>;
      })}
    </section>;
  const reportRun = evaluation?.runs.find(run => run.id === evaluation.reportRunId) ?? evaluation?.runs.at(-1);
  const pdfPrototype = PrototypeGeneratedCv !== null && new URLSearchParams(window.location.search).get('prototype') === 'pdf';
  const tutorialPrototype = PrototypeTutorial !== null && new URLSearchParams(window.location.search).get('prototype') === 'tutorial';
  const cv = evaluation?.documents.find(document => document.kind === 'cv');

  const status = <AddonStatus diagnostics={diagnostics} onSetup={() => setPage('settings')} />;
  if (page === 'settings') return <SettingsApp onBack={() => { setQualificationSearch(''); setPage('evaluation'); void refreshDiagnostics().catch(() => {}); }} onChanged={settingsChanged} workBusy={workBusy} status={status} diagnostics={diagnostics} checkDiagnostics={refreshDiagnostics} qualificationSearch={qualificationSearch} />;
  const selectedVersion = selectionVersion.current;
  if (page === 'history') return <HistoryApp onBack={() => setPage('evaluation')} workBusy={workBusy} selectedId={evaluation?.id ?? null} status={status} postgresReady={postgresReady} checkDiagnostics={refreshDiagnostics} historyRevision={historyRevision}
    onDeleteBusy={value => { historyDeletion.current = value; setHistoryDeleteBusy(value); }}
    onDeleted={id => {
      setHistoryRevision(previous => previous + 1);
      if (selectedVersion !== selectionVersion.current || !evaluation || isSessionEvaluation(evaluation) || (id !== null && evaluation.id !== id)) return;
      selectionVersion.current++;
      setEvaluation(null); setConfirmations({}); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]); setRunEvents([]);
      setEvalNotice('The selected Evaluation was deleted.');
    }}
    onSelect={evaluationId => { if (!workBusy) { setPage('evaluation'); void selectEvaluation(evaluationId); } }} />;

  const evaluationContext = evaluation && <div className="evaluation-context" key={`${evaluation.id}-${evaluation.runs.length}`}><details className="source-context" aria-label="Evaluation source snapshots"><summary>Sources used ({evaluation.snapshots.length})</summary>
          <p className="helper">{sessionOnly ? 'Read-only copies held in memory for this session only.' : 'Read-only copies saved with this Evaluation.'}</p>
         {evaluation.snapshots.length ? <ul className="snapshot-list">{evaluation.snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul> : <p className="helper">This Evaluation contains no frozen source snapshots.</p>}
       </details>
      {evaluation.runs.length ? <details aria-label="Run history"><summary>Evaluation activity ({evaluation.runs.length} {evaluation.runs.length === 1 ? 'Run' : 'Runs'})</summary><ul className="run-history">{[...evaluation.runs].reverse().map(run => <li className="run-card" key={run.id}>
         <div className="diagnostic-heading"><h4>Run {run.id}</h4><span className={`status ${run.lifecycle === 'completed' ? 'ready' : run.lifecycle === 'failed' ? 'invalid' : 'pending'}`}>{run.lifecycle}</span></div>
         {run.priorRunId && <p className="helper">{run.diagnostics?.some(d => d.kind === 'confirmations') ? 'recalculates' : 'retries'} Run {run.priorRunId}</p>}
         {run.diagnostics?.filter(diagnostic => diagnostic.kind === 'requirement_filter').map(diagnostic => <SavedRequirementFilter key={diagnostic.position} diagnostic={diagnostic} />)}
         <RunTechnicalDetails run={run} />
         <button type="button" onClick={() => void retryEvaluation(run)} disabled={!desktop || !engineReady || workBusy}>Retry Run {run.id}</button>
      </li>)}</ul></details> : null}</div>;

  const workspace = <div className="legacy-content">
        {tutorialPrototype && PrototypeTutorial && <Suspense fallback={<p>Loading tutorial prototype...</p>}><PrototypeTutorial /></Suspense>}
        <section className="glass evaluation" aria-labelledby="evaluation-title" aria-busy={evalBusy || busy}>
          <h2 id="evaluation-title">Evaluation workspace</h2>
          {evaluation?.acceptedReport && <div className="actions"><button type="button" onClick={() => setPage('settings')}>Settings</button><button type="button" onClick={() => setPage('history')}>Local History</button></div>}
          {!postgresReady && <p className="helper">{sessionNote}</p>}
          {!busy && !engineReady && <p className="helper">Evaluation requires a ready decision engine. <button type="button" onClick={() => setPage('settings')}>Set up or check Jev</button></p>}
          {billingNotice}
          {!busy && !savedConfig && <p className="helper">Open Settings to configure the source boundary before starting an Evaluation.</p>}
           {evaluation?.acceptedReport && <><textarea aria-label="Job posting" value={posting} placeholder="Paste the job posting text here" disabled={workBusy}
            autoComplete="off" spellCheck={false} onChange={event => setPosting(event.target.value)} />
          <button className="primary" type="button" onClick={() => void startEvaluation()} disabled={!canStart}>{evalBusy ? 'Evaluating...' : 'Start Evaluation'}</button></>}
          <div className="actions">
            {evalBusy && evaluation?.acceptedReport && <button type="button" onClick={() => void cancelEvaluation()} disabled={!desktop}>Cancel active Run</button>}
            {!evalBusy && evaluation?.runs.length ? <button type="button" onClick={() => void retryEvaluation()} disabled={!desktop || !engineReady || workBusy}>Retry latest Run</button> : null}
          </div>
            {evalBusy && evaluation?.acceptedReport && <p className="run-progress" role="status">{runEvents.some(event => event.activity === 'matched') ? 'Finishing your report…' : runEvents.some(event => event.activity === 'classified') ? 'Matching qualifications with your evidence…' : 'Reviewing the job requirements…'}</p>}
            {evalBusy && evaluation?.acceptedReport && runEvents.filter(event => event.filter).slice(-1).map((event, index) => <RequirementFilterSummary key={index} filter={event.filter!} />)}
           {evaluationContext}
         {evaluation?.acceptedReport && <section>
           {evaluation.acceptedReport.sources.length > 0 && <div><h3>Linked sources</h3>
             <ul className="source-list">{evaluation.acceptedReport.sources.map(source => <li key={source.url}><a href={source.url}>{source.title}</a></li>)}</ul></div>}
            {!pdfPrototype && (evaluation.posting !== posting ? directDocuments : <section className="generated-documents" aria-label="Generated documents"><h3>Generated documents</h3>
              <p className="helper">OpenCode is required only for documents. Generate from this Evaluation’s accepted report and frozen snapshots. Documents stay editable here; generation never writes source material.</p>
              {documentGate && <p className="helper" id="document-gate">{documentGate}. The accepted report and Confirmations remain available.</p>}
              <div className="actions" title={documentGate}><button type="button" aria-describedby={documentGate ? 'document-gate' : undefined} title={documentGate} onClick={() => void generateDocuments(['cv'])} disabled={!!documentGate || !desktop || workBusy}>Generate CV</button>
                <button type="button" title={documentGate} onClick={() => void generateDocuments(['cover_letter'])} disabled={!!documentGate || !desktop || workBusy}>Generate cover letter</button>
                <button type="button" title={documentGate} onClick={() => void generateDocuments(['cv', 'cover_letter'])} disabled={!!documentGate || !desktop || workBusy}>Generate both</button>
                {documentGenerating && <button type="button" onClick={() => void cancelDocuments()} disabled={!desktop}>Cancel generation</button>}</div>
             {replaceKinds.length > 0 && <div className="document-replace"><p className="history-notice" role="status">{documentNotice}</p>
                <button type="button" title={documentGate} onClick={() => void generateDocuments(replaceKinds, true)} disabled={!!documentGate || !desktop || workBusy}>Replace {replaceKinds.length === 2 ? 'both' : documentName(replaceKinds[0])}</button></div>}
             {documentNotice && replaceKinds.length === 0 && <p className="helper" role="status">{documentNotice}</p>}
             {evaluation.documents.map(document => {
               const draft = documentDrafts[document.id] ?? document.content;
               const editing = document.id in documentDrafts;
               const label = documentName(document.kind);
                 return <section className={`generated-document${document.kind === 'cv' ? ' cv-workspace' : ''}`} key={document.id}><div><label>{label}<textarea aria-label={label} value={draft} onChange={event => setDocumentDrafts(previous => ({ ...previous, [document.id]: event.target.value }))} /></label>
                    <div className="actions"><button type="button" onClick={() => void saveDocument(document)} disabled={!desktop || workBusy || !editing}>Save {label}</button>
                                         <button type="button" onClick={() => void copyDocument(document)}>Copy {label}</button>
                     {document.kind === 'cv' && <button type="button" className="primary" onClick={printCv} disabled={workBusy || !draft.trim()}>Print / Save as PDF</button>}</div></div>
                  {document.kind === 'cv' && <CvPreview markdown={draft} />}
                </section>;
             })}
            </section>)}
          </section>}
          {pdfPrototype && PrototypeGeneratedCv && <Suspense fallback={<p>Loading PDF prototype...</p>}><PrototypeGeneratedCv key={evaluation?.id ?? 'sample'} sourceMarkdown={cv ? documentDrafts[cv.id] ?? cv.content : undefined} /></Suspense>}
      </section>
  </div>;

  const navigate = (screen: DesignScreen) => {
    if (screen === 'start') {
      if (workBusy) return;
      selectionVersion.current++;
      setEvaluation(null); setConfirmations({}); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]);       setRunEvents([]); setPosting('');
      setDirectResult(null); setDirectDrafts({}); setDirectNotice('');
      setEvalNotice('');
    } else if (screen !== 'index') setReportScreen(screen);
    requestAnimationFrame(() => { window.scrollTo(0, 0); document.getElementById('main')?.focus(); });
  };
  const report = evaluation?.acceptedReport;
  const tools = <section className="workspace-tools" aria-label="Evaluation workspace">{workspace}</section>;
  return <DesignShell screen={report ? reportScreen : 'start'} onNavigate={navigate} onSettings={() => setPage('settings')} onHistory={() => setPage('history')} status={status}>
    {report && evaluation ? <ReportView screen={reportScreen} report={report} run={reportRun} lifecycle={evaluation.lifecycle} selectedCriterion={selectedCriterion}
      onNavigate={navigate} onCriterion={index => { setSelectedCriterion(index); navigate('evidence'); }} onQualification={openQualifications}
      reviewed={report.uncertainty.filter(title => confirmations[report.criteria.findIndex(criterion => criterion.title === title)]).length}
      renderControls={confirmationControls} renderEvidence={criterion => <>
        {!criterion.qualification && criterion.evidence.some(item => item.kind === 'local') && <span className="badge">CV / career materials</span>}
        {criterion.qualification?.matchKind && <p className="helper">{criterion.qualification.matchKind === 'semantic' ? 'Equivalent meaning' : 'Exact match'}</p>}
        {criterion.suggestion && <div><button type="button" className="btn" onClick={() => openQualifications(criterion.suggestion!.statement)}>suggested from memory — confirm</button><p className="helper">Remembered statement: {criterion.suggestion.statement} — {verdictLabels[criterion.suggestion.verdict]}</p>{confirmationControls(criterion.title, 'Suggested from memory', criterion.suggestion)}</div>}
        <p><strong>Why this result: </strong>{criterionExplanation(criterion)}</p>
        <p className="helper">Score contribution: <strong>{criterion.weight * (criterion.status === 'meets' ? 1 : criterion.status === 'partially_meets' ? .5 : 0)} / {criterion.weight} possible points</strong>.</p>
        {criterion.evidence.length ? <ul className="evidence-list">{criterion.evidence.map((item, index) => <EvidencePassage key={index} item={item} requirement={criterion.title} />)}</ul> : <p className="helper">{criterion.qualification ? 'Based on your answer; no source passage was used.' : 'No supporting passage is available. Missing evidence is not evidence that you lack this qualification.'}</p>}
      </>}>
      <div className="live-actions"><button type="button" className="btn" disabled={!desktop || busy || workBusy || !evaluation.reportRunId || !Object.keys(confirmations).length} onClick={() => void recalculate()}>{recalculateBusy ? 'Recalculating...' : 'Recalculate'}</button><p>{sessionOnly ? 'Recalculate creates a new in-memory Run. Qualifications are not remembered; session work is discarded on restart.' : 'Choices stay pending until Recalculate saves a new Run and remembers your qualifications.'}</p></div>
      {evalNotice ? <p className="notice" role="status">{evalNotice}</p> : null}{tools}
    </ReportView> : <StartView posting={posting} onPosting={setPosting} onSubmit={() => void startEvaluation()} canStart={canStart} running={evalBusy}
      onCancel={() => void cancelEvaluation()} canCancel={desktop}
      runInfo={evalBusy ? <>
        <p className="run-progress" role="status">{runEvents.some(event => event.activity === 'matched') ? 'Finishing your report…' : runEvents.some(event => event.activity === 'classified') ? 'Matching qualifications with your evidence…' : 'Reviewing the job requirements…'}</p>
        {runEvents.filter(event => event.filter).slice(-1).map((event, index) => <RequirementFilterSummary key={index} filter={event.filter!} />)}
      </> : undefined}>
      {evalNotice ? <p className="notice" role="status">{evalNotice}</p> : null}
      {desktop && !busy && (!savedConfig || !engineReady) && <p className="notice">Open Settings to configure your sources and check Jev before starting an Evaluation.</p>}
      {(evaluation || !postgresReady || (!busy && (!engineReady || !savedConfig))) && <div className="legacy-content">
        {tutorialPrototype && PrototypeTutorial && <Suspense fallback={<p>Loading tutorial prototype...</p>}><PrototypeTutorial /></Suspense>}
        {!postgresReady && <p className="helper">{sessionNote}</p>}
        {!busy && !engineReady && <p className="helper">Evaluation requires a ready decision engine. <button type="button" onClick={() => setPage('settings')}>Set up or check Jev</button></p>}
        {billingNotice}
        {!busy && !savedConfig && <p className="helper">Open Settings to configure the source boundary before starting an Evaluation.</p>}
        {!evalBusy && evaluation?.runs.length ? <div className="actions"><button type="button" onClick={() => void retryEvaluation()} disabled={!desktop || !engineReady || workBusy}>Retry latest Run</button></div> : null}
        {evaluationContext}
      </div>}
      <div className="legacy-content">{directDocuments}</div>
    </StartView>}
  </DesignShell>;
}

export default function App() {
  if (DesignPreview && new URLSearchParams(window.location.search).has('design')) return <Suspense fallback={<p>Loading design preview…</p>}><DesignPreview /></Suspense>;
  return <EvaluationApp />;
}
