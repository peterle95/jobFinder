import { lazy, Suspense, useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { emit, listen } from '@tauri-apps/api/event';
import { generatorLabels, generatorPrivacy, useDocumentAuthoring, type DocumentGenerator, type GeneratedDocument } from './DocumentAuthoring';
import { DesignShell, SplitWorkspace, ReportView, criterionExplanation, type DesignScreen, type SplitTask } from './EvaluationViews';
import './Settings.css';

const PrototypeGeneratedCv = import.meta.env.DEV ? lazy(() => import('./PrototypeGeneratedCv')) : null;
const PrototypeTutorial = import.meta.env.DEV ? lazy(() => import('./PrototypeTutorial')) : null;
const DesignPreview = import.meta.env.DEV ? lazy(() => import('./DesignPreview')) : null;
const LearningHistory = lazy(() => import('./LearningHistory'));
export const settingsPreview = import.meta.env.DEV && new URLSearchParams(location.search).get('preview') === 'settings' && !isTauri();

export const OPEN_EVALUATION_EVENT = 'jobfinder:open-evaluation';
export const HISTORY_CHANGED_EVENT = 'jobfinder:history-changed';

export type Config = {
  schemaVersion?: number;
  repository: string;
  workingDirectory: string;
  careerMaterialPaths: string[];
  englishPrimaryCvPath?: string;
  germanPrimaryCvPath?: string;
  preparedParagraphsPath?: string;
  primaryCvsConfigured?: true;
  dbHost: string;
  dbPort: number;
  dbName: string;
  dbUser: string;
  passwordEnv?: string;
  decisionProvider?: string;
  decisionEndpoint?: string;
  communityConsentEndpoint?: string | null;
  documentGenerator?: DocumentGenerator;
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
  purpose?: 'evaluation' | 'document_generation'; durationMs?: number | null;
  stageTimings?: { promptBuildMs: number; modelRunMs: number; normalizationMs: number; persistenceMs: number } | null;
};
const isEvaluationRun = (run: Run) => (run.purpose ?? 'evaluation') === 'evaluation';
type Evaluation = {
    id: string; posting: string; lifecycle: string; acceptedReport: Report | null; reportRunId?: string | null; createdAt: string;
  snapshots: SourceSnapshot[]; runs: Run[]; documents: GeneratedDocument[];
};
type EvaluationHistory = Pick<Evaluation, 'id' | 'lifecycle' | 'createdAt'> & { title: string; score: number | null; recommendation: string | null };
const defaults: Config = {
  repository: '', workingDirectory: '', careerMaterialPaths: [], dbHost: '127.0.0.1', dbPort: 5432,
  schemaVersion: 2, dbName: 'jobfinder', dbUser: 'jobfinder',
  decisionProvider: 'gemini',
  decisionEndpoint: 'https://generativelanguage.googleapis.com/v1beta/decisions',
};
// Mirror of DEFAULT_DOCUMENT_GENERATOR (setup.rs): the saved configuration omits the default.
const defaultDocumentGenerator: DocumentGenerator = 'algorithm';

function careerMaterialPaths(config: Config) {
  return [...new Set([config.englishPrimaryCvPath, config.germanPrimaryCvPath, ...config.careerMaterialPaths].filter((path): path is string => !!path))];
}

function editPrimaryCvs(config: Config): Config {
  if (config.englishPrimaryCvPath || config.germanPrimaryCvPath || config.primaryCvsConfigured) return config;
  const [englishPrimaryCvPath, ...others] = config.careerMaterialPaths;
  return { ...config, englishPrimaryCvPath, careerMaterialPaths: others };
}

// Mirror of backend provider_privacy (setup.rs): shown before picking and alongside Runs.
const jevEndpointDefault = 'https://api.typesafe.ai/v1/systemone';
const layaEndpoint = 'https://api.laya.community/v1/systemone';
const localEndpointDefault = 'http://127.0.0.1:8080/v1/systemone';
const clefEndpointTemplate = 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-flash';
const clefOmniEndpointTemplate = 'https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-omni';
const providerPrivacy: Record<string, string> = {
  gemini: 'Gemini hosted: selected career text and retrieved saved statements leave the device to Google; the no-cost API tier is for prototyping.',
  jev: 'Jev hosted: selected career text and retrieved saved statements leave the device to TypeSafe. OpenCode is separate and handles optional document generation and feedback.',
  'clef-flash': 'Free-tier hosted: selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets.',
  'clef-omni': 'Free-tier hosted (larger model): selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets. Uses roughly 4x the daily allocation per Run.',
  laya: 'Community endpoint: selected career text and retrieved saved statements leave the device to the community Provider, rate-limited per IP; requests may be stored. Avoid sensitive Career Materials.',
  local: 'Local-only: Career Materials stay on this device; no career text leaves the machine.',
};
const clefEndpointFor = (provider?: string) =>
  provider === 'clef-omni' ? clefOmniEndpointTemplate : clefEndpointTemplate;
const isClefProvider = (provider?: string) => provider === 'clef-flash' || provider === 'clef-omni';
// Each selectable Provider keeps its own default recipient.
const providerEndpointDefault = (provider?: string) =>
  provider === 'local' ? localEndpointDefault : isClefProvider(provider) ? clefEndpointFor(provider)
  : provider === 'laya' ? layaEndpoint : provider === 'jev' ? jevEndpointDefault : defaults.decisionEndpoint;
const privacyFor = (provider?: string) =>
  (provider && providerPrivacy[provider]) ?? 'Hosted: selected career text and retrieved saved statements leave the device to the configured Provider.';
const isCommunityEndpoint = (endpoint?: string) => {
  try { return new URL(endpoint ?? '').hostname.replace(/\.$/, '') === 'api.laya.community'; }
  catch { return false; }
};

const sessionNote = 'Postgres and OpenCode are optional add-ons. Evaluate now; connect Postgres for history and saved documents. OpenCode is needed for freely written documents and Apply feedback. Session work is discarded on restart.';
const storageReady = (diagnostics: Diagnostic[]) => ['postgres', 'migrations'].every(id => diagnostics.some(item => item.id === id && item.status === 'ready'));
const isSessionEvaluation = (evaluation: Evaluation | null) => evaluation?.id.startsWith('session-') ?? false;
const engineDiagnosticIds = ['gemini', 'jev', 'clef-flash', 'clef-omni', 'laya', 'decision-engine', 'local'];
const providerNames: Record<string, string> = { gemini: 'Gemini Decision 1', jev: 'Jev', 'clef-flash': 'clef-flash', 'clef-omni': 'clef-omni', laya: 'Laya', local: 'Local sidecar' };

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

  const refreshFromEffect = useEffectEvent(() => refresh());

  useEffect(() => {
    void refreshFromEffect();
    if (!desktop) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    (async () => {
      try {
        unlisten = await listen(HISTORY_CHANGED_EVENT, () => {
          void refreshFromEffect();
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

function RememberedQualificationsPanel({ search, setSearch, disabled, onSummary }: {
  search: string; setSearch: (value: string) => void; disabled: boolean; onSummary: (value: string) => void;
}) {
  const [qualifications, setQualifications] = useState<RememberedQualification[] | null>(null);
  const [busy, setBusy] = useState(true);
  const [notice, setNotice] = useState('Loading Remembered Qualifications...');
  const visible = qualifications?.filter(item => item.normalizedStatement.toLowerCase().includes(search.trim().toLowerCase()));
  const counts = qualifications && `${qualifications.length} saved · ${qualifications.filter(item => item.verdict === 'have').length} Have · ${qualifications.filter(item => item.verdict === 'partially_have').length} Partially have · ${qualifications.filter(item => item.verdict === 'have_not').length} Have not`;

  useEffect(() => {
    onSummary(qualifications ? `${qualifications.length} saved` : busy ? 'Loading saved answers…' : 'Saved answers unavailable');
  }, [busy, onSummary, qualifications]);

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
    if (busy || disabled) return;
    setBusy(true);
    try {
      await invoke('delete_remembered_qualification', { statement });
      setQualifications(previous => previous?.filter(item => item.normalizedStatement !== statement) ?? null);
      setNotice('');
    } catch {
      setNotice('Remembered Qualification could not be removed. Check PostgreSQL and try again.');
    } finally { setBusy(false); }
  }

  return <section aria-label="Remembered Qualifications" aria-busy={busy}>
    {((!qualifications?.length && !settingsPreview) || busy || notice) && <button type="button" onClick={() => void refresh()} disabled={busy}>Refresh</button>}
    {notice && <p role="status">{notice}</p>}
    {qualifications && <input type="search" aria-label="Search qualifications" value={search} placeholder="Search answers" onChange={event => setSearch(event.target.value)} />}
    {qualifications && (qualifications.length ? <ul className="settings-records" aria-label={counts ?? undefined}>{visible?.map(item => <li key={item.normalizedStatement}>
      <details>
        <summary>{item.normalizedStatement}</summary>
        <span>{verdictLabels[item.verdict]}</span> · <time className="helper" dateTime={item.updatedAt.slice(0, 10)}>{item.updatedAt.slice(0, 10)}</time>
        {!busy && !notice && <button type="button" onClick={() => void refresh()}>Refresh</button>}
      </details>
      <button type="button" aria-label={`Remove ${item.normalizedStatement}`} disabled={busy || disabled} onClick={() => void remove(item.normalizedStatement)}>Remove</button>
    </li>)}</ul> : <small>Nothing saved</small>)}
    {!!qualifications?.length && visible?.length === 0 && <small>No matching answers</small>}
  </section>;
}

const settingsCards = {
  career: { title: 'Career materials', icon: 'M3 19V5a1 1 0 0 1 1-1h6l2 3h8a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1ZM3 10h18' },
  decision: { title: 'Decision engine', icon: 'M6 6h12v12H6zM10 10h4v4h-4zM9 2v4m6-4v4M9 18v4m6-4v4M2 9h4m-4 6h4m12-6h4m-4 6h4' },
  generator: { title: 'Document generator', icon: 'M14 3H5v18h14V8zM14 3v5h5M9 13h6m-6 4h6' },
  qualifications: { title: 'Qualifications', icon: 'M4 3h16v18H4zM8 9l2 2 5-5M8 16h8' },
  learning: { title: 'Learning history', icon: 'M3 12a9 9 0 1 1 3 6M3 5v7h7m2-5v6l4 2' },
  storage: { title: 'Local storage', icon: 'M3 6a9 3.5 0 1 0 18 0 9 3.5 0 1 0-18 0v12a9 3.5 0 0 0 18 0V6M3 12a9 3.5 0 0 0 18 0' },
} as const;
type SettingsCard = keyof typeof settingsCards;
type SettingsPanel = SettingsCard | 'setup' | 'checks';
const settingsPanels = {
  ...settingsCards,
  setup: { title: 'Set up jobFinder', description: 'Choose your read-only sources and the engine used for Evaluations.' },
  checks: { title: 'Setup checks', description: 'Checks use saved settings. Unavailable checks recheck automatically while the window is visible.' },
};
const reviewLinkPrefix = '#/settings/review-';
const chevronPath = 'M9 5l7 7-7 7';
const closePath = 'M6 6l12 12M6 18 18 6';
const repositoryRequired = 'Enter a repository folder path.';
const shortProviders: Record<string, string> = {
  gemini: 'Gemini', 'clef-flash': 'Clef Flash', 'clef-omni': 'Clef Omni', jev: 'Jev', laya: 'Laya', local: 'Local',
};
const shortGenerators = { algorithm: 'Built-in', opencode: 'OpenCode' };
const loadedNotice = 'Saved settings loaded. Checks use saved settings only.';

function providerHint(provider: string) {
  if (provider === 'local') return 'Offline · Evidence stays on this device.';
  if (provider === 'laya') return 'Community endpoint · Shares job and career data with an independent operator.';
  return `Job text and selected evidence go to ${shortProviders[provider] ?? provider}.`;
}

function generatorHint(generator: DocumentGenerator) {
  return generator === 'algorithm' ? 'CVs and letters stay on this device.' : 'OpenCode may send source material to its model provider.';
}

function SettingsIcon({ path }: { path: string }) {
  return <svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round"><path d={path} /></svg>;
}

function SettingsApp({ onBack, onChanged, workBusy, buildNotice, diagnostics, checkDiagnostics, qualificationSearch, initialPanel }: {
  onBack: () => void; onChanged: () => void; workBusy: boolean; buildNotice: ReactNode; diagnostics: Diagnostic[];
  checkDiagnostics: () => Promise<Diagnostic[]>; qualificationSearch: string; initialPanel: SettingsPanel | null;
}) {
  // A dialog starts from saved values, never from unsubmitted overview edits.
  const [dialogConfig, setDialogConfig] = useState(defaults);
  const [quickConfig, setQuickConfig] = useState(defaults);
  const baseline = useRef(defaults);
  const [decisionKey, setDecisionKey] = useState('');
  const [replaceKey, setReplaceKey] = useState(false);
  const [checked, setChecked] = useState(false);
  const [adminUser, setAdminUser] = useState('postgres');
  const [adminPassword, setAdminPassword] = useState('');
  const [savedConfig, setSavedConfig] = useState<Config | null>(null);
  const [snapshots, setSnapshots] = useState<SourceSnapshot[]>([]);
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState('Loading local setup...');
  const [savedNotice, setSavedNotice] = useState('');
  const [layaWarning, setLayaWarning] = useState<string | null>(null);
  const [localEngine, setLocalEngine] = useState('Julia-1');
  const [search, setSearch] = useState(qualificationSearch);
  const [qualificationSummary, setQualificationSummary] = useState('Loading saved answers…');
  const [learningSummary, setLearningSummary] = useState('Loading Writing Preferences…');
  const [panel, setPanel] = useState<SettingsPanel | null>(() =>
    window.location.hash.startsWith(reviewLinkPrefix) ? 'learning' : initialPanel);
  const [reviewHash, setReviewHash] = useState(() => window.location.hash);
  const config = panel ? dialogConfig : quickConfig;
  const setConfig = panel ? setDialogConfig : setQuickConfig;
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const consent = useRef<HTMLDialogElement>(null);
  const consentCancel = useRef<HTMLButtonElement>(null);
  const firstCard = useRef<HTMLButtonElement>(null);
  const overview = useRef<HTMLElement>(null);
  const desktop = isTauri() || settingsPreview;
  const blocked = busy || loading || workBusy || !desktop;
  const editPanel = panel === 'setup' || panel === 'career' || panel === 'decision' || panel === 'generator' || panel === 'storage';
  const needsRepository = !savedConfig && panel !== 'career' && panel !== 'setup';
  const workBusyNotice = workBusy && <p className="split-help" role="status">An operation is still running. Go back to view progress or cancel the active Run before changing settings.</p>;

  useLayoutEffect(() => {
    if (!panel) return;
    if (dialog.current && !dialog.current.open) dialog.current.showModal();
    heading.current?.focus();
  }, [panel]);

  useLayoutEffect(() => {
    if (!layaWarning) return;
    consent.current?.showModal();
    consentCancel.current?.focus();
  }, [layaWarning]);

  useEffect(() => {
    function openReview() {
      setReviewHash(window.location.hash);
      if (!busy && !dialog.current?.open && window.location.hash.startsWith(reviewLinkPrefix)) setPanel('learning');
    }
    window.addEventListener('hashchange', openReview);
    return () => window.removeEventListener('hashchange', openReview);
  }, [busy]);

  function closePanel(saved = false) {
    if (panel) dialog.current?.close();
    if (panel === 'setup' && saved) firstCard.current?.focus();
    else if (document.activeElement === document.body) overview.current?.focus();
    setPanel(null);
    if (!saved && savedConfig) setNotice('');
    setReplaceKey(false);
    setChecked(false);
    setDialogConfig(baseline.current);
    if (saved) setQuickConfig(baseline.current);
    setDecisionKey('');
    setAdminUser('postgres');
    setAdminPassword('');
    setLocalEngine('Julia-1');
    setSearch('');
    if (window.location.hash.startsWith(reviewLinkPrefix)) {
      window.history.replaceState(null, '', '#/settings');
      setReviewHash('#/settings');
    }
  }

  function closeConsent(accepted: boolean) {
    consent.current?.close();
    if (accepted && layaWarning) {
      setDecisionKey('');
      setConfig({ ...config, decisionProvider: 'laya', decisionEndpoint: layaWarning, communityConsentEndpoint: layaWarning });
    }
    setLayaWarning(null);
  }

  function pickProvider(value: string) {
    setReplaceKey(false);
    if (settingsPreview) {
      setConfig(previous => ({ ...previous, decisionProvider: value }));
      return;
    }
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
          : providerEndpointDefault(value) }));
    }
  }

  const refreshFromEffect = useEffectEvent(() => checkDiagnostics());

  async function notifyHistoryChanged() {
    try {
      await emit(HISTORY_CHANGED_EVENT);
    } catch { /* history also refreshes when opened */
    }
  }

  useEffect(() => {
    if (!desktop) {
      setNotice('Browser preview only. Open the desktop app to save settings and run local checks.');
      setLoading(false);
      return;
    }
    async function load() {
      try {
        const loaded = await invoke<Loaded>('load_config');
        baseline.current = loaded.config ? editPrimaryCvs(loaded.config) : loaded.defaults ?? defaults;
        setDialogConfig(baseline.current);
        setQuickConfig(baseline.current);
        setSavedConfig(loaded.config);
        setNotice(loaded.config ? loadedNotice : 'Welcome. Add your local settings to begin.');
        await refreshFromEffect();
      } catch {
        setNotice('Desktop setup could not be loaded. Restart jobFinder and check access to its app configuration folder.');
      } finally { setLoading(false); }
    }
    void load();
  }, [desktop]);

  async function save(event: FormEvent) {
    event.preventDefault();
    if (blocked || (panel && !editPanel) || needsRepository) return;
    if (!panel && isClefProvider(config.decisionProvider) && config.decisionEndpoint?.includes('ACCOUNT_ID')) {
      setDialogConfig(config);
      setPanel('decision');
      setNotice('Enter your Cloudflare account ID in Connection settings before saving.');
      return;
    }
    if (!config.repository.trim()) {
      setNotice(repositoryRequired);
      return;
    }
    if (!settingsPreview && (config.decisionProvider === 'laya' || isCommunityEndpoint(config.decisionEndpoint))
      && config.communityConsentEndpoint !== config.decisionEndpoint) {
      setLayaWarning(config.decisionEndpoint || layaEndpoint);
      return;
    }
    setBusy(true);
    try {
      if ((panel === 'setup' || panel === 'decision') && decisionKey && config.decisionProvider !== 'local') {
        const secret = decisionKey;
        setDecisionKey('');
        const result = await invoke<Diagnostic>('save_decision_key', { provider: config.decisionProvider || 'gemini', key: secret });
        if (result.status !== 'ready') { setNotice(result.message); return; }
      }
      const englishPrimaryCvPath = config.englishPrimaryCvPath?.trim() || undefined;
      const germanPrimaryCvPath = config.germanPrimaryCvPath?.trim() || undefined;
      const careerMaterialPaths = config.careerMaterialPaths.map(path => path.trim()).filter(Boolean);
      const submitted: Config = {
        ...config, englishPrimaryCvPath, germanPrimaryCvPath, careerMaterialPaths,
        preparedParagraphsPath: config.preparedParagraphsPath?.trim() || undefined,
        primaryCvsConfigured: !englishPrimaryCvPath && !germanPrimaryCvPath && careerMaterialPaths.length ? true : undefined,
      };
      const result = await invoke<Diagnostic>('save_config', { config: submitted });
      if (result.status !== 'ready') setNotice(result.message);
      else {
        setNotice('');
        baseline.current = submitted;
        setSnapshots([]);
        try { await checkDiagnostics(); }
        catch { setNotice('Settings were saved, but diagnostics could not complete. Open Setup checks and select Check again.'); }
        try {
          const saved = await invoke<Loaded>('load_config');
          setSavedConfig(saved.config);
          if (saved.config) {
            baseline.current = editPrimaryCvs(saved.config);
            onChanged();
            await notifyHistoryChanged();
            setSavedNotice(result.message);
            closePanel(true);
          }
          else setNotice('Settings were saved, but the source boundary could not be reloaded. Review the paths and save again.');
        } catch {
          setSavedConfig(null);
          setNotice('Settings were saved, but the source boundary could not be reloaded. Restart jobFinder before processing.');
        }
      }
    } catch {
      setNotice('Settings could not be saved. Restart jobFinder and check app configuration folder permissions.');
    } finally { setBusy(false); }
  }

  async function check() {
    if (busy || loading || !desktop) return;
    setBusy(true);
    try { await checkDiagnostics(); setChecked(true); setNotice(''); }
    catch { setNotice('Checks could not complete. Restart the desktop app and try again.'); }
    finally { setBusy(false); }
  }

  async function provision(event: FormEvent) {
    event.preventDefault();
    if (blocked || !savedConfig) return;
    const password = adminPassword;
    setAdminPassword('');
    setBusy(true);
    try {
      const result = await invoke<Diagnostic>('provision_database', { user: adminUser, password });
      setNotice(result.message);
      await checkDiagnostics();
      if (result.status === 'ready') { onChanged(); await notifyHistoryChanged(); }
    } catch { setNotice('Database setup could not finish. Start PostgreSQL and retry the one-time administrator prompt.'); }
    finally { setBusy(false); }
  }

  async function checkSources() {
    if (busy || loading || !desktop || !savedConfig) return;
    setBusy(true);
    try {
      const captured = await invoke<SourceSnapshot[]>('snapshot_sources', { paths: careerMaterialPaths(savedConfig) });
      setSnapshots(captured);
      setNotice(`${captured.length} selected source${captured.length === 1 ? '' : 's'} read successfully into frozen snapshots.`);
    } catch {
      setSnapshots([]);
      setNotice('Selected sources could not be snapshotted. Restore missing files, remove invalid paths, save, and try again.');
    } finally { setBusy(false); }
  }

  function textField(key: 'workingDirectory' | 'dbHost' | 'dbName' | 'dbUser', label: string, placeholder?: string) {
    return <label>{label}<input required={key !== 'workingDirectory'} value={config[key]} placeholder={placeholder}
      autoComplete="off" spellCheck={false}
      onChange={event => setConfig({ ...config, [key]: event.target.value })} /></label>;
  }

  const postgresReady = storageReady(diagnostics);
  const provider = savedConfig?.decisionProvider || 'gemini';
  const engine = diagnostics.find(item => item.id === provider) ?? diagnostics.find(item => item.id === 'decision-engine');
  const generator = savedConfig?.documentGenerator ?? defaultDocumentGenerator;
  const openCodeStatus = diagnostics.find(item => item.id === 'opencode')?.status;
  const generatorReady = generator !== 'opencode' || openCodeStatus === 'ready';
  const setupReady = !!savedConfig && diagnostics.some(item => item.id === 'configuration' && item.status === 'ready')
    && engine?.status === 'ready' && generatorReady;
  const readiness = !desktop ? 'Setup checks · Desktop only' : !diagnostics.length ? 'Setup checks · Checking…'
    : setupReady ? 'Setup ready' : 'Setup needs attention';
  const sourcePaths = savedConfig ? careerMaterialPaths(savedConfig) : [];
  const summaries: Record<SettingsCard, string> = {
    career: savedConfig ? `${sourcePaths.length} ${sourcePaths.length === 1 ? 'file' : 'files'} · Read-only` : 'Read-only sources not configured',
    decision: shortProviders[provider] ?? 'Configured Provider',
    generator: shortGenerators[generator],
    qualifications: !desktop ? 'Available in the desktop app' : savedConfig ? qualificationSummary : 'Save setup to connect PostgreSQL',
    learning: desktop ? learningSummary : 'Available in the desktop app',
    storage: `PostgreSQL · ${postgresReady ? 'History on' : diagnostics.length ? 'History off' : 'Not checked'}`,
  };

  const quickProvider = quickConfig.decisionProvider || 'gemini';
  const quickGenerator = quickConfig.documentGenerator ?? defaultDocumentGenerator;
  const quickBlocked = blocked || !savedConfig;
  const endpointField = <label>{panel === 'setup' ? 'Decision-engine endpoint' : 'Endpoint'}
    <input value={config.decisionEndpoint ?? ''} placeholder={panel === 'setup' ? providerEndpointDefault(config.decisionProvider) : 'Provider default'}
      autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, decisionEndpoint: event.target.value, communityConsentEndpoint: null })} />
  </label>;
  const storageFields = <fieldset disabled={blocked}>
    {panel === 'setup' && <legend>Local PostgreSQL</legend>}
    <div className="fields">{textField('dbHost', 'PostgreSQL host', '127.0.0.1')}
      <label>Port<input type="number" required min="1" max="65535" value={config.dbPort} onChange={event => setConfig({ ...config, dbPort: Number(event.target.value) })} /></label>
      {textField('dbName', 'Database')}{textField('dbUser', 'User')}
    </div>
    <details className="settings-details" open={panel === 'setup' || undefined}>
      <summary><SettingsIcon path={chevronPath} />Working directory</summary>
      {textField('workingDirectory', panel === 'setup' ? 'OpenCode working directory' : 'OpenCode folder', 'Automatic')}
      <p className="helper" hidden={panel !== 'setup'}>Only loopback PostgreSQL is supported. Connecting Postgres starts history with future Evaluations; session work is not migrated.</p>
    </details>
  </fieldset>;
  return <div className="split-workspace split-settings-page">
    <header className="split-header">
      <a className="split-brand" href="#main" onClick={event => { event.preventDefault(); onBack(); }}><span aria-hidden="true">jf</span>jobFinder</a>
      <nav aria-label="Workspace"><button type="button" onClick={onBack}><span aria-hidden="true">←</span> Back to Evaluation</button></nav>
    </header>
    <main className="split-main settings-overview" id="main" tabIndex={-1} ref={overview}>
      <div className="settings-heading">
        <h1>Settings</h1>
        <button type="button" className="settings-readiness" disabled={busy} aria-haspopup="dialog" onClick={() => setPanel('checks')}>
          <span className={`settings-readiness-dot${setupReady ? ' ready' : ''}`} aria-hidden="true" />{readiness}<SettingsIcon path={chevronPath} />
        </button>
      </div>
      {!panel && workBusyNotice}
      <form className="split-card settings-quick" aria-labelledby="defaults-title" onSubmit={save} onChange={() => { setNotice(''); setSavedNotice(''); }}>
        <div className="settings-heading">
          <h2 id="defaults-title">Defaults</h2>
          <output hidden={notice === loadedNotice || (!!panel && !savedNotice)}>{panel ? savedNotice : notice || savedNotice}</output>
        </div>
        <div className="fields">
          <div>
            <label>Evaluation provider<select name="decisionProvider" disabled={quickBlocked} aria-describedby="quick-provider-help"
              value={quickProvider} onChange={event => pickProvider(event.target.value)}>
              {Object.entries(shortProviders).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
            </select></label>
            <small id="quick-provider-help">{providerHint(quickProvider)}</small>
          </div>
          <div>
            <label>New documents<select name="documentGenerator" disabled={quickBlocked} aria-describedby="quick-generator-help"
              value={quickGenerator} onChange={event => setQuickConfig({ ...quickConfig, documentGenerator: event.target.value as DocumentGenerator })}>
              {Object.entries(shortGenerators).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
            </select></label>
            <small id="quick-generator-help">{generatorHint(quickGenerator)}</small>
          </div>
          <button type="submit" className="split-primary" disabled={quickBlocked}>Save defaults</button>
        </div>
      </form>
      <div className="settings-grid">
        {(Object.keys(settingsCards) as SettingsCard[]).map(id => <button type="button" ref={id === 'career' ? firstCard : undefined} key={id}
          className="split-card settings-card" disabled={busy} aria-haspopup="dialog" onClick={() => setPanel(id)}>
          <span className="settings-card-icon"><SettingsIcon path={settingsCards[id].icon} /></span><SettingsIcon path={chevronPath} />
          <span className="settings-card-copy">{settingsCards[id].title}<small>{summaries[id]}</small></span>
        </button>)}
      </div>
      <div className="settings-caption">
        {!savedConfig && desktop && !loading && <button className="split-button split-secondary" type="button" aria-haspopup="dialog" onClick={() => setPanel('setup')}>{settingsPanels.setup.title}</button>}
        {buildNotice}
      </div>
    </main>
    <dialog ref={dialog} className="split-card settings-dialog" aria-labelledby="settings-dialog-title"
      onCancel={event => { event.preventDefault(); if (!busy) closePanel(); }}>
      {panel && <>
        <div className="settings-heading">
          <h1 id="settings-dialog-title" tabIndex={-1} ref={heading}>{settingsPanels[panel].title}</h1>
          <button type="button" className="split-button settings-close" aria-label="Close dialog" disabled={busy} onClick={() => closePanel()}><SettingsIcon path={closePath} /></button>
        </div>
        {(panel === 'setup' || (panel === 'checks' && !setupReady)) && <p className="settings-description">{settingsPanels[panel].description}</p>}
        {workBusyNotice}
      </>}
      {editPanel && <form id="settings-edit" onSubmit={save} onInvalid={event => {
        // The browser can only focus and explain an invalid field once it is visible.
        const disclosure = event.target instanceof HTMLElement ? event.target.closest('details') : null;
        if (disclosure) disclosure.open = true;
      }}>
        {(panel === 'setup' || panel === 'career') && <fieldset disabled={blocked}>
          {panel === 'setup' && <legend>Local directories</legend>}
          <div className="fields">
          <div className="settings-full">
            <div className="field-label-row">
              {panel === 'career' && savedConfig ? <details className="settings-inline settings-folder">
                <summary id="folder-label" title="Review and check saved sources">Read-only folder</summary>
                <section aria-labelledby="sources-title" aria-busy={busy}>
                  <h2 id="sources-title">Saved source boundary</h2>
                  <p className="source-path">{savedConfig.repository}</p>
                  <ul className="source-list">{sourcePaths.map(path => <li key={path}>{path}</li>)}</ul>
                  <button type="button" onClick={() => void checkSources()} disabled={busy || loading || !desktop || !sourcePaths.length}>Check selected sources</button>
                  {snapshots.length > 0 && <ul className="snapshot-list">{snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul>}
                </section>
              </details> : <label className="field-name" htmlFor="repository-field">{panel === 'setup' ? 'General information repository' : 'Read-only folder'}</label>}
              <span className="field-help" hidden={panel !== 'setup'}><button type="button" className="help-dot" aria-label="What is the General information repository?" aria-describedby="repository-help">?</button>
                <span className="help-popup" role="tooltip" id="repository-help">Read-only source boundary: the app may only read files inside this folder plus the career-material files listed below. No Obsidian vault? Point it at any existing folder, e.g. the folder holding your CVs, and list your files below; only those files are evaluated.</span></span>
            </div>
            <input id="repository-field" aria-labelledby={panel === 'career' && savedConfig ? 'folder-label' : undefined} required pattern={/\s*\S[\s\S]*/.source} title={repositoryRequired}
              value={config.repository} placeholder={'C:\\Users\\you\\Career'} autoComplete="off" spellCheck={false}
              aria-describedby="repository-help" onChange={event => setConfig({ ...config, repository: event.target.value })} />
          </div>
          <label>{panel === 'setup' ? 'English Primary CV' : 'English CV'}<input value={config.englishPrimaryCvPath ?? ''} aria-describedby="career-material-help" placeholder="Optional · .md or .txt"
            autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, englishPrimaryCvPath: event.target.value })} /></label>
          <label>{panel === 'setup' ? 'German Primary CV' : 'German CV'}<input value={config.germanPrimaryCvPath ?? ''} aria-describedby="career-material-help" placeholder="Optional · .md or .txt"
            autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, germanPrimaryCvPath: event.target.value })} /></label>
          </div>
          <details className="settings-details"><summary><SettingsIcon path={chevronPath} />Additional files</summary>
            <div className="fields">
            <label>Prepared paragraphs<input placeholder="Markdown file" value={config.preparedParagraphsPath ?? ''} aria-describedby="prepared-paragraphs-help"
              autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, preparedParagraphsPath: event.target.value })} /></label>
            <label>Other files<textarea rows={2} aria-describedby="career-material-help" value={config.careerMaterialPaths.join('\n')} placeholder="One path per line"
              autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, careerMaterialPaths: event.target.value.split(/\r?\n/) })} /></label>
            </div>
            <p className="helper" hidden={panel !== 'setup'} id="prepared-paragraphs-help">Use a UTF-8 Markdown file in your folder for built-in cover letters.</p>
            <p className="helper" hidden={panel !== 'setup'} id="career-material-help">Enter one absolute path per line. Keep sources outside the working and app-data directories.</p>
          </details>
        </fieldset>}
        {(panel === 'setup' || panel === 'decision') && <fieldset disabled={blocked}>
          {panel === 'setup' && <legend>Decision engine</legend>}
          <label>{panel === 'setup' ? 'Decision-engine provider' : 'Evaluation provider'}<select aria-describedby="decision-privacy" value={config.decisionProvider || 'gemini'} onChange={event => pickProvider(event.target.value)}>
            {Object.entries(shortProviders).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
          </select></label>
          <p className="helper setup-privacy" id="decision-privacy">{panel === 'setup' ? privacyFor(config.decisionProvider) : providerHint(config.decisionProvider || 'gemini')}</p>
          <details className="settings-details" key={config.decisionProvider === 'local' ? 'local' : 'remote'} open={panel === 'setup' || undefined}
            ref={element => { if (element && config.decisionEndpoint?.includes('ACCOUNT_ID')) element.open = true; }}>
          <summary><SettingsIcon path={chevronPath} />{config.decisionProvider === 'local' ? 'Local setup' : 'Connection settings'}</summary>
          {config.decisionProvider === 'local' && <details className="settings-inline" open={panel === 'setup' || undefined}>
            <summary><small>Run Julia-1 or kev-0.8B on 127.0.0.1:8080. No API key needed.</small></summary>
            <label>Local engine setup<select value={localEngine} onChange={event => setLocalEngine(event.target.value)}>
              <option value="Julia-1">Julia-1</option><option value="Kev-0.8B">kev-0.8B</option>
            </select></label>
            <p className="helper">Download llama.cpp b11513 and ggml-org/{localEngine}-GGUF, {localEngine}-Q8_0.gguf. This build supports the native SystemOne API; a chat-only model cannot serve it. Start: <code>{`llama-server -m ${localEngine}-Q8_0.gguf --alias ${localEngine}-Q8_0 --host 127.0.0.1 --port 8080 -np 1 -c 8192 -b 8192 -ub 8192 --offline`}</code>. Keep the endpoint at {localEndpointDefault}. Restart the sidecar with the chosen weights, then save your changes. This selector only changes setup instructions, not the running server; Runs record its returned model. Downloads, trade-offs and offline verification are documented in docs/local-sidecar.md. After downloading, no key or network is needed.</p>
            {endpointField}
          </details>}
          {config.decisionProvider !== 'local' && <>
            {isClefProvider(config.decisionProvider) && <p className="helper">Replace ACCOUNT_ID in the endpoint with your Cloudflare account ID before saving and checking setup.</p>}
            {endpointField}
            {settingsPreview ? <button type="button" className="settings-readiness settings-key" onClick={() => setReplaceKey(true)}>
              {replaceKey ? 'Demo key replaced' : 'Replace demo key'}
            </button> : panel !== 'setup' && <button type="button" className="settings-readiness settings-key" aria-expanded={replaceKey}
              onClick={() => { setReplaceKey(!replaceKey); setDecisionKey(''); }}>{replaceKey ? 'Keep saved key' : 'Replace API key'}</button>}
          </>}
          <div hidden={settingsPreview || (panel !== 'setup' && !replaceKey)}>
            {panel !== 'setup' && <p className="helper">{privacyFor(config.decisionProvider)}</p>}
            <label>Decision-engine key<input type="password" aria-describedby="setup-security" disabled={config.decisionProvider === 'local'} autoComplete="new-password" value={decisionKey} onChange={event => setDecisionKey(event.target.value)} placeholder={config.decisionProvider === 'local' ? 'No key needed for the local sidecar' : 'Leave blank to keep the saved key'} /></label>
            <p className="helper" id="setup-security">Secrets are stored in your OS credential manager. The working directory and database settings have automatic defaults.</p>
          </div>
          </details>
        </fieldset>}
        {(panel === 'setup' || panel === 'generator') && <fieldset disabled={blocked}>
          {panel === 'setup' && <legend>Document generator</legend>}
          <label>New documents<select aria-describedby="generator-privacy" value={config.documentGenerator ?? defaultDocumentGenerator}
            onChange={event => setConfig({ ...config, documentGenerator: event.target.value as DocumentGenerator })}>
            {Object.entries(panel === 'setup' ? generatorLabels : shortGenerators).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
          </select></label>
          <p className="helper setup-privacy" id="generator-privacy">{panel === 'setup' ? generatorPrivacy[config.documentGenerator ?? defaultDocumentGenerator] : generatorHint(config.documentGenerator ?? defaultDocumentGenerator)}</p>
        </fieldset>}
        {panel === 'storage' && storageFields}
        {panel === 'setup' && <details className="settings-details">
          <summary><SettingsIcon path={chevronPath} />Advanced local settings</summary>
          {storageFields}
        </details>}
        {needsRepository && desktop && <p className="split-help">Save a Career Materials folder first. <button className="split-button split-secondary" type="button" disabled={blocked} onClick={() => setPanel('setup')}>{settingsPanels.setup.title}</button></p>}
      </form>}
      {panel === 'storage' && <>
        {savedConfig && diagnostics.some(item => item.id === 'postgres' && item.status !== 'ready') && <form onSubmit={provision}>
          <fieldset disabled={blocked}><legend>One-time PostgreSQL setup</legend>
            <p className="helper">Install and start PostgreSQL first. Authorize creation of the saved application role and database using a local superuser. This password is used once and never saved.</p>
            <label>PostgreSQL administrator<input required autoComplete="username" value={adminUser} onChange={event => setAdminUser(event.target.value)} /></label>
            <label>Administrator password<input type="password" autoComplete="off" value={adminPassword} onChange={event => setAdminPassword(event.target.value)} /></label>
            <button type="submit">Create local database</button>
          </fieldset>
        </form>}
      </>}
      <div hidden={panel !== 'qualifications'}>
        {!postgresReady && <p className="helper">Connect Postgres to save and reuse Remembered Qualifications. Confirmations still recalculate the current session report.</p>}
        {desktop && savedConfig && <RememberedQualificationsPanel key={`${savedConfig.dbHost}:${savedConfig.dbPort}/${savedConfig.dbName}/${savedConfig.dbUser}:${postgresReady}`}
          search={search} setSearch={setSearch} disabled={blocked} onSummary={setQualificationSummary} />}
      </div>
      {desktop && <Suspense fallback={panel === 'learning' ? <p>Loading Learning History…</p> : null}>
        <LearningHistory active={panel === 'learning'} disabled={blocked} reviewHash={reviewHash} onSummary={setLearningSummary}
          preview={settingsPreview} onClose={saved => { closePanel(); if (saved && settingsPreview) setSavedNotice('Saved in preview'); }} />
      </Suspense>}
      {!desktop && (panel === 'learning' || panel === 'qualifications') && <p>Available in the desktop app.</p>}
      {panel === 'checks' && <div aria-busy={busy || loading}>
        {!setupReady && <p className="helper">{sessionNote}</p>}
        {setupReady && <ul className="settings-records">{[
          { title: 'Decision engine', checks: diagnostics.filter(item => item === engine || item.id === 'configuration') },
          { title: 'OpenCode', checks: diagnostics.filter(item => item.id === 'opencode') },
          { title: 'PostgreSQL', checks: diagnostics.filter(item => item.id === 'postgres' || item.id === 'migrations') },
        ].map(({ title, checks }) => {
          const ready = checks.length > 0 && checks.every(item => item.status === 'ready') && (title !== 'PostgreSQL' || postgresReady);
          return <li key={title}>
            <details open={!ready || undefined}>
              <summary>{title}</summary>
              {checks.map(item => <small key={item.id}>{item.message}</small>)}
            </details>
            <span className="settings-result"><span className={`settings-readiness-dot${ready ? ' ready' : ''}`} />{ready ? 'Ready' : 'Unavailable'}</span>
          </li>;
        })}</ul>}
        {!setupReady && <ul className="diagnostics">{diagnostics.map(item => <li key={item.id}>
          <div className="diagnostic-heading"><h3>{({ configuration: 'Configuration', gemini: 'Gemini Decision 1 (Google AI Studio)', jev: 'Jev / TypeSafe', 'clef-flash': 'clef-flash (free-tier hosted)', 'clef-omni': 'clef-omni (free-tier hosted, larger)', laya: 'Laya (community)', local: 'Local sidecar', opencode: 'OpenCode', postgres: 'PostgreSQL', migrations: 'Migrations' } as Record<string, string>)[item.id] ?? item.id}</h3><span className={`status ${item.status}`}>{item.status}</span></div>
          <p>{item.message}</p>
        </li>)}</ul>}
        <div className="actions settings-actions">
          <output>{settingsPreview ? checked ? '3 of 3 ready · Demo' : 'Sample results' : checked ? 'Checks complete' : 'Saved settings'}</output>
          <button type="button" className="settings-readiness" onClick={() => void check()} disabled={busy || loading || !desktop}>{busy ? 'Checking...' : 'Check again'}</button>
        </div>
      </div>}
      {panel && notice && notice !== loadedNotice && <p className="notice" role="status">{notice}</p>}
      {editPanel && <div className="actions settings-actions">
        <button type="button" disabled={busy} onClick={() => closePanel()}>Cancel</button>
        <button className="split-primary" form="settings-edit" disabled={blocked || needsRepository} type="submit">{panel === 'setup' ? 'Save & check setup' : 'Save changes'}</button>
      </div>}
    </dialog>
    {layaWarning && <dialog ref={consent} className="split-card settings-dialog" role="alertdialog"
      aria-labelledby="community-warning-title" aria-describedby="community-warning-copy"
      onCancel={event => { event.preventDefault(); closeConsent(false); }}>
      <h1 id="community-warning-title">Community endpoint warning</h1>
      <p id="community-warning-copy">{providerPrivacy.laya} Use the community endpoint?</p>
      <p>Recipient: {layaWarning}</p>
      <div className="actions settings-actions">
        <button ref={consentCancel} type="button" className="split-button" onClick={() => closeConsent(false)}>Not now</button>
        <button type="button" className="split-button split-primary" disabled={blocked} onClick={() => closeConsent(true)}>Accept and use community</button>
      </div>
    </dialog>}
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
  const generation = run.purpose === 'document_generation';
  return <details className="technical-details" onToggle={event => setExpanded(event.currentTarget.open)}>
    <summary>Technical details</summary>
    {expanded && <>
      <dl className="run-metadata"><div><dt>Provider</dt><dd>{run.provider ?? (generation ? 'unknown' : 'jev')}</dd></div><div><dt>Endpoint</dt><dd>{run.endpoint ?? (generation ? 'unknown' : 'https://api.typesafe.ai/v1/systemone')}</dd></div><div><dt>Model</dt><dd>{run.model}</dd></div><div><dt>Method</dt><dd>{run.effort}</dd></div>
        <div><dt>Prompt version</dt><dd>{run.promptVersion}</dd></div><div><dt>Contract</dt><dd>{run.contractVersion}</dd></div>
        {run.durationMs != null && <div><dt>Execution duration</dt><dd>{run.durationMs} ms</dd></div>}
      </dl>
      {run.stageTimings && <p className="helper">Prompt {run.stageTimings.promptBuildMs} ms · Model {run.stageTimings.modelRunMs} ms · Validation {run.stageTimings.normalizationMs} ms · Storage {run.stageTimings.persistenceMs} ms</p>}
      <p className="helper">{!generation ? privacyFor(run.provider ?? 'jev')
        : run.provider === 'local' ? 'Generated on this device by the built-in algorithm; no career text left the machine.'
        : 'OpenCode uses its own provider configuration; the downstream recipient was not observed by jobFinder.'}</p>
      {/* Both have their own views; the explanation is shown with the document it describes. */}
      {run.diagnostics?.filter(diagnostic => !['requirement_filter', 'document_explanation'].includes(diagnostic.kind)).map(diagnostic => <div key={diagnostic.position}>
        <h4>{diagnostic.kind}</h4><pre tabIndex={0} aria-label={`${diagnostic.kind} diagnostic`}>{new TextDecoder().decode(new Uint8Array(diagnostic.content))}</pre>
      </div>)}
    </>}
  </details>;
}

function EvaluationApp() {
  const [reportScreen, setReportScreen] = useState<'review' | 'breakdown' | 'evidence'>('review');
  const [selectedCriterion, setSelectedCriterion] = useState(0);
  const [startTask, setStartTask] = useState<SplitTask>('Evaluate');
  const [page, setPage] = useState<'evaluation' | 'history' | 'settings'>(() =>
    window.location.hash.startsWith('#/settings') ? 'settings' : window.location.hash.startsWith('#/history') ? 'history' : 'evaluation');
  const [settingsPanel, setSettingsPanel] = useState<SettingsPanel | null>(null);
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
  const [evaluationOperation, setEvaluationOperation] = useState<'running' | 'loading' | null>(null);
  const [evalNotice, setEvalNotice] = useState('');
  const [historyDeleteBusy, setHistoryDeleteBusy] = useState(false);
  const historyDeletion = useRef(false);
  const [historyRevision, setHistoryRevision] = useState(0);
  const desktop = isTauri();
  const evalBusy = evaluationOperation !== null;
  const engineReady = diagnostics.some(item => engineDiagnosticIds.includes(item.id) && item.status === 'ready');
  const opencodeReady = diagnostics.some(item => item.id === 'opencode' && item.status === 'ready');
  const postgresReady = storageReady(diagnostics);
  const sessionOnly = evaluation ? isSessionEvaluation(evaluation) : !postgresReady;
  const paths = savedConfig ? careerMaterialPaths(savedConfig) : undefined;
  // OpenCode readiness gates documents only when OpenCode is the chosen generator; the authoring hook applies it.
  const documentGate = !postgresReady || sessionOnly ? 'Connect Postgres and start a new Evaluation to save Generated Documents' : '';
  const directGate = !desktop ? 'Open the desktop app to tailor documents'
    : !savedConfig ? 'Open Settings to configure your career materials first'
    : !posting.trim() ? 'Paste the job posting above first' : '';
  const externalWorkBusy = evalBusy || recalculateBusy || historyDeleteBusy;
  const authoring = useDocumentAuthoring({
    evaluation: evaluation?.acceptedReport ? evaluation : null, posting, paths,
    availability: { saved: documentGate, direct: directGate, desktop, opencodeReady },
    defaultGenerator: savedConfig?.documentGenerator ?? defaultDocumentGenerator, blocked: externalWorkBusy, split: !evaluation?.acceptedReport,
    onDocumentsChange: (evaluationId, update) => setEvaluation(previous => previous?.id === evaluationId ? { ...previous, documents: update(previous.documents) } : previous),
    refreshActivity: async evaluationId => {
      const version = selectionVersion.current;
      const loaded = await invoke<Evaluation>('load_evaluation', { evaluation_id: evaluationId });
      if (version === selectionVersion.current) {
        setEvaluation(previous => previous?.id === evaluationId ? { ...previous, runs: loaded.runs } : previous);
      }
      await notifyHistoryChanged();
    },
    refreshReadiness: refreshDiagnostics,
  });
  const workBusy = externalWorkBusy || authoring.busy;

  function updateDiagnostics(checks: Diagnostic[]) {
    setDiagnostics(checks);
    if (checks.some(item => item.id === 'opencode' && item.status === 'ready')) {
      authoring.readinessRestored();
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

  const refreshDiagnosticsFromEffect = useEffectEvent(() => refreshDiagnostics());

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
    setEvaluation(null); authoring.reset();
    setRunEvents([]);
    setEvalNotice('Settings updated.');
    void loadSavedConfig();
  }

  function openSettings(panel: SettingsPanel | null = null) {
    setSettingsPanel(panel);
    setPage('settings');
  }

  function openQualifications(statement: string) {
    setQualificationSearch(statement.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim());
    openSettings('qualifications');
  }

  const focusPage = page === 'evaluation' && evaluation?.acceptedReport ? 'report' : page;
  useEffect(() => {
    document.getElementById('main')?.focus();
  }, [focusPage]);

  useEffect(() => {
    if (!desktop) {
      setEvalNotice('Browser preview only. Open the desktop app to run Evaluations.');
      setBusy(false);
      return;
    }
    async function load() {
      await loadSavedConfig();
      await refreshDiagnosticsFromEffect().catch(() => {});
      setBusy(false);
    }
    void load();
  }, [desktop]);

  useEffect(() => {
    if (!desktop || busy || workBusy) return;
    const check = () => {
      if (document.visibilityState !== 'hidden') void refreshDiagnosticsFromEffect().catch(() => {});
    };
    const retry = diagnostics.some(item => engineDiagnosticIds.includes(item.id) && item.status === 'unavailable')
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
    setStartTask('Evaluate');
    setConfirmations({});
    setEvaluationOperation('running');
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
    } finally { setEvaluationOperation(null); }
  }

  async function startEvaluation() {
    if (!savedConfig || !posting.trim()) return;
    setEvaluation(null); authoring.reset();
    await runEvaluation('start_evaluation', { posting, paths: careerMaterialPaths(savedConfig) });
  }

  async function retryEvaluation(priorRun = latestEvaluationRun) {
    if (!evaluation || !priorRun || !isEvaluationRun(priorRun)) return;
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
    setStartTask('Evaluate');
    setConfirmations({});
    setEvaluationOperation('loading');
    setRunEvents([]);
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
    } finally { if (version === selectionVersion.current) setEvaluationOperation(null); }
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
    function undo() {
      setConfirmations(previous => {
        const { [index]: _, ...remaining } = previous;
        return remaining;
      });
    }
    if (heading === 'strength' || heading === 'gap') {
      const strength = heading === 'strength';
      if (evaluation?.acceptedReport?.criteria[index]?.status !== (strength ? 'meets' : 'misses')) return null;
      const verdict = strength ? 'have_not' : 'have';
      const label = pending ? `Undo correction: ${item}` : `Remove ${heading}: ${item}`;
      return <>
        {pending && <span className="helper" role="status">Pending: {confirmationLabels[pending]}</span>}
        <button type="button" className="correct-finding" aria-label={label} disabled={disabled}
          title={pending ? 'Undo' : confirmationLabels[verdict]}
          onClick={pending ? undo : () => setConfirmations(previous => ({ ...previous, [index]: verdict }))}>
          {pending ? 'Undo' : '×'}
        </button>
      </>;
    }
    return <div className="choices" role="group" aria-label={`${heading}: ${item}`}>
      {suggestion ? <button type="button" aria-pressed={pending === suggestion.verdict} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: suggestion.verdict }))}>Confirm: {confirmationLabels[suggestion.verdict]}</button> : <>
        <button type="button" aria-pressed={pending === 'have'} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: 'have' }))}>I have this</button>
        <button type="button" aria-pressed={pending === 'partially_have'} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: 'partially_have' }))}>I partially have this</button>
        <button type="button" aria-label="I don't have this" aria-pressed={pending === 'have_not'} disabled={disabled} onClick={() => setConfirmations(previous => ({ ...previous, [index]: 'have_not' }))}>I don’t have this</button>
      </>}
      {pending && <><span className="helper">Pending: {confirmationLabels[pending]}</span>
        <button type="button" disabled={disabled} onClick={undo}>Undo</button></>}
      {index < 0 && <span className="helper">Informational notice; no qualification to confirm.</span>}
    </div>;
  }

   const billingSwitch = diagnostics.find(item => ['gemini', 'jev', 'clef-flash', 'clef-omni', 'decision-engine'].includes(item.id) && item.status === 'unavailable' && /402|payment required|billing/i.test(item.message));
   const billingNotice = billingSwitch && <p className="notice" role="status">{billingSwitch.message} <button type="button" onClick={() => openSettings('decision')}>Go to Settings to switch provider</button></p>;
   const canStart = !busy && !workBusy && desktop && engineReady && !!posting.trim() && !!paths?.length;
  const latestEvaluationRun = evaluation?.runs.filter(isEvaluationRun).at(-1);
  const reportRun = evaluation?.runs.find(run => run.id === evaluation.reportRunId && isEvaluationRun(run));
  const pdfPrototype = PrototypeGeneratedCv !== null && new URLSearchParams(window.location.search).get('prototype') === 'pdf';
  const tutorialPrototype = PrototypeTutorial !== null && new URLSearchParams(window.location.search).get('prototype') === 'tutorial';

  const status = <><AddonStatus diagnostics={diagnostics} onSetup={() => openSettings('checks')} />{authoring.buildNotice}</>;
  if (page === 'settings') return <SettingsApp onBack={() => { setQualificationSearch(''); setPage('evaluation'); void refreshDiagnostics().catch(() => {}); }} onChanged={settingsChanged} workBusy={workBusy} buildNotice={authoring.buildNotice}
    diagnostics={diagnostics} checkDiagnostics={refreshDiagnostics} qualificationSearch={qualificationSearch} initialPanel={settingsPanel} />;
  const selectedVersion = selectionVersion.current;
  if (page === 'history') return <HistoryApp onBack={() => setPage('evaluation')} workBusy={workBusy} selectedId={evaluation?.id ?? null} status={status} postgresReady={postgresReady} checkDiagnostics={refreshDiagnostics} historyRevision={historyRevision}
    onDeleteBusy={value => { historyDeletion.current = value; setHistoryDeleteBusy(value); }}
    onDeleted={id => {
      setHistoryRevision(previous => previous + 1);
      if (selectedVersion !== selectionVersion.current || !evaluation || isSessionEvaluation(evaluation) || (id !== null && evaluation.id !== id)) return;
      selectionVersion.current++;
      setEvaluation(null); setConfirmations({}); authoring.reset('saved'); setRunEvents([]);
      setEvalNotice('The selected Evaluation was deleted.');
    }}
    onSelect={evaluationId => { if (!workBusy) { setPage('evaluation'); void selectEvaluation(evaluationId); } }} />;

  const evaluationContext = evaluation && <div className="evaluation-context" key={`${evaluation.id}-${evaluation.runs.length}`}><details className="source-context" aria-label="Evaluation source snapshots"><summary>Sources used ({evaluation.snapshots.length})</summary>
          <p className="helper">{sessionOnly ? 'Read-only copies held in memory for this session only.' : 'Read-only copies saved with this Evaluation.'}</p>
         {evaluation.snapshots.length ? <ul className="snapshot-list">{evaluation.snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul> : <p className="helper">This Evaluation contains no frozen source snapshots.</p>}
       </details>
      {evaluation.runs.length ? <details aria-label="Run history"><summary>Evaluation activity ({evaluation.runs.length} {evaluation.runs.length === 1 ? 'Run' : 'Runs'})</summary><ul className="run-history">{[...evaluation.runs].reverse().map(run => <li className="run-card" key={run.id}>
         <div className="diagnostic-heading"><h4>Run {run.id}</h4><span className={`status ${run.lifecycle === 'completed' ? 'ready' : run.lifecycle === 'failed' ? 'invalid' : 'pending'}`}>{run.lifecycle}</span></div>
         <p className="helper">{run.purpose === 'document_generation' ? 'Document generation' : 'Evaluation'}</p>
         {run.priorRunId && <p className="helper">{run.purpose === 'document_generation' ? 'uses report from' : run.diagnostics?.some(d => d.kind === 'confirmations') ? 'recalculates' : 'retries'} Run {run.priorRunId}</p>}
         {run.diagnostics?.filter(diagnostic => diagnostic.kind === 'requirement_filter').map(diagnostic => <SavedRequirementFilter key={diagnostic.position} diagnostic={diagnostic} />)}
         <RunTechnicalDetails run={run} />
         {isEvaluationRun(run) && <button type="button" onClick={() => void retryEvaluation(run)} disabled={!desktop || !engineReady || workBusy}>Retry Run {run.id}</button>}
      </li>)}</ul></details> : null}</div>;

  const runProgress = <>
    <p className="run-progress" role="status">{runEvents.some(event => event.activity === 'matched') ? 'Finishing your report…' : runEvents.some(event => event.activity === 'classified') ? 'Matching qualifications with your evidence…' : 'Reviewing the job requirements…'}</p>
    {runEvents.filter(event => event.filter).slice(-1).map((event, index) => <RequirementFilterSummary key={index} filter={event.filter!} />)}
  </>;
  const workspace = <div className="legacy-content">
        {tutorialPrototype && PrototypeTutorial && <Suspense fallback={<p>Loading tutorial prototype...</p>}><PrototypeTutorial /></Suspense>}
        <section className="glass evaluation" aria-labelledby="evaluation-title" aria-busy={evalBusy || busy}>
          <h2 id="evaluation-title">Evaluation workspace</h2>
          {evaluation?.acceptedReport && <div className="actions"><button type="button" onClick={() => openSettings()}>Settings</button><button type="button" onClick={() => setPage('history')}>Local History</button></div>}
          {!postgresReady && <p className="helper">{sessionNote}</p>}
          {!busy && !engineReady && <p className="helper">Evaluation requires a ready decision engine. <button type="button" onClick={() => openSettings('checks')}>Set up or check Jev</button></p>}
          {billingNotice}
          {!busy && !savedConfig && <p className="helper">Open Settings to configure the source boundary before starting an Evaluation.</p>}
           {evaluation?.acceptedReport && <><textarea aria-label="Job posting" value={posting} placeholder="Paste the job posting text here" disabled={workBusy}
            autoComplete="off" spellCheck={false} onChange={event => setPosting(event.target.value)} onBlur={authoring.suggestCompany} />
          <button className="primary" type="button" onClick={() => void startEvaluation()} disabled={!canStart}>{evalBusy ? 'Evaluating...' : 'Start Evaluation'}</button></>}
          <div className="actions">
             {evalBusy && evaluation?.acceptedReport && <button type="button" onClick={() => void cancelEvaluation()} disabled={!desktop}>Cancel active Run</button>}
            {!evalBusy && latestEvaluationRun ? <button type="button" onClick={() => void retryEvaluation()} disabled={!desktop || !engineReady || workBusy}>Retry latest Run</button> : null}
          </div>
             {evalBusy && evaluation?.acceptedReport && runProgress}
           {evaluationContext}
         {evaluation?.acceptedReport && <section>
           {evaluation.acceptedReport.sources.length > 0 && <div><h3>Linked sources</h3>
             <ul className="source-list">{evaluation.acceptedReport.sources.map(source => <li key={source.url}><a href={source.url}>{source.title}</a></li>)}</ul></div>}
             {!pdfPrototype && authoring.workspace}
          </section>}
          {pdfPrototype && PrototypeGeneratedCv && <Suspense fallback={<p>Loading PDF prototype...</p>}><PrototypeGeneratedCv key={evaluation?.id ?? 'sample'} sourceMarkdown={authoring.cvMarkdown} /></Suspense>}
      </section>
  </div>;

  const navigate = (screen: DesignScreen) => {
    if (screen === 'start') {
      if (workBusy) return;
      selectionVersion.current++;
      setEvaluation(null); setConfirmations({}); authoring.reset(); setRunEvents([]); setPosting('');
      setEvalNotice('');
      setStartTask('Evaluate');
    } else if (screen !== 'index') setReportScreen(screen);
    requestAnimationFrame(() => { window.scrollTo(0, 0); document.getElementById('main')?.focus(); });
  };
  const report = evaluation?.acceptedReport;
  if (!report || !evaluation) {
    const engine = diagnostics.find(item => item.id === savedConfig?.decisionProvider)
      ?? diagnostics.find(item => engineDiagnosticIds.includes(item.id));
    const provider = savedConfig?.decisionProvider || engine?.id;
    const engineName = providerNames[provider ?? ''] ?? 'Decision engine';
    return <SplitWorkspace posting={posting} onPosting={setPosting} onPostingBlur={authoring.suggestCompany}
      onSubmit={() => void startEvaluation()} canStart={canStart} running={evaluationOperation === 'running'} onCancel={() => void cancelEvaluation()} canCancel={desktop}
      task={startTask} onTask={setStartTask} onSettings={() => openSettings()} onManageSources={() => openSettings('career')} onHistory={() => setPage('history')} onNew={() => navigate('start')}
      sources={paths?.map(path => ({ path, primary: path === savedConfig?.englishPrimaryCvPath ? 'English' : path === savedConfig?.germanPrimaryCvPath ? 'German' : undefined })) ?? []}
      settings={<>
        <p className="split-help">{engineName}: {engine?.status ?? (desktop && busy ? 'checking' : 'not checked')} · {postgresReady ? 'Local history on' : diagnostics.length ? 'Local session only — history off' : 'History not checked'}</p>
        {engine && engine !== billingSwitch && <p className="split-help">{engine.message}</p>}
        {!postgresReady && <p className="split-help">{sessionNote}</p>}
      </>}
      readiness={<>
        {desktop && !busy && !savedConfig && <p className="split-help">Open Settings to configure the source boundary before starting an Evaluation.</p>}
        {desktop && !busy && !engineReady && <p className="split-help">Evaluation requires a ready decision engine. <button className="split-button split-secondary" type="button" onClick={() => openSettings('checks')}>{provider === 'jev' ? 'Set up or check Jev' : 'Check decision engine'}</button></p>}
        {billingNotice}
      </>}
      documents={authoring.workspace} documentsBusy={authoring.busy} status={desktop ? status : authoring.buildNotice} notice={evalNotice} runInfo={runProgress}>
      {(tutorialPrototype || evaluation) && <>
        {tutorialPrototype && PrototypeTutorial && <Suspense fallback={<p>Loading tutorial prototype...</p>}><PrototypeTutorial /></Suspense>}
        {!evalBusy && latestEvaluationRun && <button className="split-button split-secondary" type="button" onClick={() => void retryEvaluation()} disabled={!desktop || !engineReady || workBusy}>Retry latest Run</button>}
        {evaluationContext}
      </>}
    </SplitWorkspace>;
  }
  const tools = <section className="workspace-tools" aria-label="Evaluation workspace">{workspace}</section>;
  return <DesignShell screen={reportScreen} onNavigate={navigate} status={status}>
    <ReportView screen={reportScreen} report={report} run={reportRun} lifecycle={evaluation.lifecycle} selectedCriterion={selectedCriterion}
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
    </ReportView>
  </DesignShell>;
}

export default function App() {
  if (DesignPreview && new URLSearchParams(window.location.search).has('design')) return <Suspense fallback={<p>Loading design preview…</p>}><DesignPreview /></Suspense>;
  return <EvaluationApp />;
}
