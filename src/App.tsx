import { useEffect, useState, type FormEvent } from 'react';
import { Channel, invoke, isTauri } from '@tauri-apps/api/core';

export type Config = {
  repository: string;
  workingDirectory: string;
  opencodeExecutable: string;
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
type Loaded = { config: Config | null; diagnostic: Diagnostic; defaultOpencodeExecutable: string };
type SourceSnapshot = { sourcePath: string; content: number[]; byteLength: number; modifiedUnixMs: number | null };
type RunEvent = { contractVersion: string; type: string; activity?: string; lifecycle?: string; outcome?: string };
type Evidence = { kind: string; source: string; excerpt?: string | null; url?: string | null };
type Criterion = { title: string; weight: number; status: string; rationale: string; evidence: Evidence[] };
type Report = {
  score: number; recommendation: string; criteria: Criterion[];
  strengths: string[]; gaps: string[]; uncertainty: string[]; conflicts: string[]; actions: string[];
  sources: { title: string; url: string }[];
};
type RunDiagnostic = { position: number; kind: string; content: number[]; recordedAt: string };
type Run = {
  id: string; priorRunId: string | null; purpose: 'evaluation' | 'document_generation'; lifecycle: string; promptVersion: string; contractVersion: string;
  model: string; effort: string; durationMs: number | null; diagnostics?: RunDiagnostic[];
};
type GeneratedDocument = { id: string; kind: 'cv' | 'cover_letter'; generatedContent: string; content: string; updatedAt: string; generationRunId: string | null };
type Evaluation = {
    id: string; posting: string; lifecycle: string; acceptedReport: Report | null; acceptedRunId: string | null; createdAt: string;
  snapshots: SourceSnapshot[]; runs: Run[]; documents: GeneratedDocument[];
};
type EvaluationHistory = Pick<Evaluation, 'id' | 'lifecycle' | 'createdAt'> & { title: string; score: number | null; recommendation: string | null };
type QualityReviewTarget = { kind: 'evaluation' } | { kind: 'generatedDocument'; documentId: string };
type QualityReviewRequest = QualityReviewScores & { evaluationId: string; target: QualityReviewTarget; verdict: string; notes?: string };
type QualityReviewPreview = { previewId: string; recordPath: string; indexPath: string };
type QualityReviewConfirmation = { recordPath: string; indexPath: string; indexUpdated: boolean };
type QualityReviewScores = { factuality: number; evidenceSupport: number; jobRelevance: number; usability: number };
const defaults: Config = {
  repository: '', workingDirectory: '', opencodeExecutable: '', careerMaterialPaths: [], dbHost: '127.0.0.1', dbPort: 5432,
  dbName: 'jobfinder', dbUser: 'postgres', passwordEnv: '',
};

export default function App() {
  const [config, setConfig] = useState(defaults);
  const [savedConfig, setSavedConfig] = useState<Config | null>(null);
  const [snapshots, setSnapshots] = useState<SourceSnapshot[]>([]);
  const [diagnostics, setDiagnostics] = useState<Diagnostic[]>([]);
  const [busy, setBusy] = useState(true);
  const [notice, setNotice] = useState('Loading local setup...');
  const [posting, setPosting] = useState('');
  const [promptVersion, setPromptVersion] = useState<'evaluation.v1' | 'evaluation.v2'>('evaluation.v1');
  const [model, setModel] = useState('');
  const [variant, setVariant] = useState('');
  const [timeoutMs, setTimeoutMs] = useState('');
  const [runEvents, setRunEvents] = useState<RunEvent[]>([]);
  const [evaluation, setEvaluation] = useState<Evaluation | null>(null);
  const [history, setHistory] = useState<EvaluationHistory[]>([]);
  const [historyNotice, setHistoryNotice] = useState('');
  const [evalBusy, setEvalBusy] = useState(false);
  const [evalNotice, setEvalNotice] = useState('Enter a job posting, then start the Evaluation against the saved sources.');
  const [documentBusy, setDocumentBusy] = useState(false);
  const [documentNotice, setDocumentNotice] = useState('');
  const [replaceKinds, setReplaceKinds] = useState<GeneratedDocument['kind'][]>([]);
  const [documentDrafts, setDocumentDrafts] = useState<Record<string, string>>({});
  const [reviewTarget, setReviewTarget] = useState<QualityReviewTarget | null>(null);
  const [reviewScores, setReviewScores] = useState<QualityReviewScores>({ factuality: 0, evidenceSupport: 0, jobRelevance: 0, usability: 0 });
  const [reviewVerdict, setReviewVerdict] = useState('');
  const [reviewNotes, setReviewNotes] = useState('');
  const [reviewPreview, setReviewPreview] = useState<QualityReviewPreview | null>(null);
  const [reviewBusy, setReviewBusy] = useState(false);
  const [reviewNotice, setReviewNotice] = useState('');
  const [view, setView] = useState<'evaluation' | 'settings' | 'history'>('evaluation');
  const desktop = isTauri();

  async function refresh() {
    setDiagnostics(await invoke<Diagnostic[]>('run_diagnostics'));
  }

  async function refreshHistory() {
    if (!desktop) return;
    try { setHistory(await invoke<EvaluationHistory[]>('list_evaluations')); setHistoryNotice(''); }
    catch { setHistoryNotice('Local history is unavailable. Check PostgreSQL and refresh.'); }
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
        const saved = loaded.config;
        if (saved) { setConfig(saved); setSavedConfig(saved); }
        else setConfig(previous => ({ ...previous, opencodeExecutable: loaded.defaultOpencodeExecutable || defaults.opencodeExecutable }));
        setDiagnostics([loaded.diagnostic]);
        setNotice(saved ? 'Saved settings loaded. Checks use saved settings only.' : 'Welcome. Add your local settings to begin.');
        await refresh();
        if (saved) await refreshHistory();
      } catch {
        setNotice('Desktop setup could not be loaded. Restart jobFinder and check access to its app configuration folder.');
      } finally { setBusy(false); }
    }
    void load();
  }, [desktop]);

  async function save(event: FormEvent) {
    event.preventDefault();
    if (documentBusy) return;
    setBusy(true);
    try {
      const result = await invoke<Diagnostic>('save_config', { config });
      setNotice(result.message);
      if (result.status === 'ready') {
        setSavedConfig(null);
        setSnapshots([]);
          setEvaluation(null); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]); resetQualityReview();
        setRunEvents([]);
        setHistory([]);
        setHistoryNotice('');
        try { await refresh(); }
        catch { setNotice('Settings were saved, but diagnostics could not complete. Use Check saved settings to try again.'); }
        try {
          const saved = await invoke<Loaded>('load_config');
           if (saved.config) { setConfig(saved.config); setSavedConfig(saved.config); }
           if (saved.config) await refreshHistory();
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

  async function runEvaluation(command: 'start_evaluation' | 'retry_evaluation', arguments_: Record<string, unknown>) {
    setEvalBusy(true);
    setRunEvents([]);
    setEvalNotice('Evaluation running. Watch streamed lifecycle below.');
    try {
      const onEvent = new Channel<RunEvent>((event) => setRunEvents(previous => [...previous, event]));
      const result = await invoke<Evaluation>(command, {
        ...arguments_, model: model.trim() || null, variant: variant.trim() || null,
        timeoutMs: timeoutMs ? Number(timeoutMs) : null, onEvent,
      });
      setEvaluation(result);
      resetQualityReview();
      await refreshHistory();
      const latestRun = result.runs.at(-1);
      setEvalNotice(latestRun?.lifecycle === 'completed' && result.acceptedReport
        ? `Evaluation ${result.lifecycle}. Report accepted with score ${result.acceptedReport.score}/100.`
        : `Run ${latestRun?.lifecycle ?? result.lifecycle}. No report was accepted; review the Run lifecycle.`);
    } catch {
      setEvalNotice('The Evaluation could not complete. Verify PostgreSQL and OpenCode readiness, then retry.');
    } finally { setEvalBusy(false); }
  }

  async function startEvaluation() {
    if (!savedConfig || !posting.trim()) return;
    setEvaluation(null); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]); resetQualityReview();
    await runEvaluation('start_evaluation', { posting, paths: savedConfig.careerMaterialPaths, promptVersion });
  }

  function startAnotherEvaluation() {
    setEvaluation(null); setPosting(''); setRunEvents([]); setDocumentDrafts({}); setDocumentNotice(''); setReplaceKinds([]); resetQualityReview();
    setEvalNotice('Enter a job posting, then start the Evaluation against the saved sources.');
    setView('evaluation');
  }

  async function retryEvaluation() {
    const priorRun = evaluation?.runs.at(-1);
    if (!evaluation || !priorRun) return;
    await runEvaluation('retry_evaluation', { evaluationId: evaluation.id, priorRunId: priorRun.id, promptVersion });
  }

  async function cancelEvaluation() {
    setEvalNotice('Cancelling the active Run...');
    try { await invoke('cancel_active_evaluation'); }
    catch { setEvalNotice('Cancellation could not be requested. Wait for the current terminal outcome, then retry.'); }
  }

  async function selectEvaluation(evaluationId: string) {
    setEvalBusy(true);
    setRunEvents([]);
    setDocumentDrafts({});
    setDocumentNotice('');
    setReplaceKinds([]);
    resetQualityReview();
    setEvalNotice('Loading the selected Evaluation from local history...');
    try {
      const selected = await invoke<Evaluation>('load_evaluation', { evaluationId });
      setEvaluation(selected);
      setEvalNotice(`Evaluation ${selected.lifecycle} loaded.`);
      setView('evaluation');
    } catch {
      setEvalNotice('This Evaluation could not be loaded. Refresh local history and try again.');
    } finally { setEvalBusy(false); }
  }

  const documentName = (kind: GeneratedDocument['kind']) => kind === 'cv' ? 'CV' : 'cover letter';

  function clearQualityReviewPreview() {
    setReviewPreview(null);
  }

  function resetQualityReview() {
    setReviewTarget(null);
    clearQualityReviewPreview();
    setReviewNotice('');
  }

  function selectQualityReviewTarget(target: QualityReviewTarget) {
    setReviewTarget(target);
    clearQualityReviewPreview();
    setReviewNotice('');
  }

  function setQualityReviewScore(score: keyof QualityReviewScores, value: string) {
    setReviewScores(previous => ({ ...previous, [score]: Number(value) }));
    clearQualityReviewPreview();
    setReviewNotice('');
  }

  async function previewQualityReview() {
    if (!desktop || !evaluation || !reviewTarget || !reviewVerdict.trim()) return;
    const request: QualityReviewRequest = {
      evaluationId: evaluation.id,
      target: reviewTarget,
      ...reviewScores,
      verdict: reviewVerdict.trim(),
      ...(reviewNotes.trim() ? { notes: reviewNotes.trim() } : {}),
    };
    setReviewBusy(true);
    setReviewNotice('Preparing a Quality Review preview...');
    try {
      setReviewPreview(await invoke<QualityReviewPreview>('preview_quality_review', { request }));
      setReviewNotice('Preview ready. No files have been written.');
    } catch {
      clearQualityReviewPreview();
      setReviewNotice('Quality Review preview could not be prepared. Reload the Evaluation and try again.');
    } finally { setReviewBusy(false); }
  }

  async function confirmQualityReview() {
    if (!desktop || !reviewPreview) return;
    setReviewBusy(true);
    try {
      const confirmation = await invoke<QualityReviewConfirmation>('confirm_quality_review', { previewId: reviewPreview.previewId });
      clearQualityReviewPreview();
      setReviewNotice(confirmation.indexUpdated
        ? 'Quality Review saved.'
        : 'Quality Review saved, but its index could not be refreshed.');
    } catch {
      clearQualityReviewPreview();
      setReviewNotice('Quality Review could not be confirmed. Preview the current target again before writing.');
    } finally { setReviewBusy(false); }
  }

  function cancelQualityReviewPreview() {
    clearQualityReviewPreview();
    setReviewNotice('Quality Review preview cancelled. Nothing was written.');
  }

  async function generateDocuments(kinds: GeneratedDocument['kind'][], replaceExisting = false) {
    if (!evaluation) return;
    resetQualityReview();
    setDocumentBusy(true);
    setDocumentNotice(replaceExisting ? 'Replacing generated content from frozen snapshots...' : 'Generating from frozen snapshots...');
    try {
      const documents = await invoke<GeneratedDocument[]>('generate_documents', { request: { evaluationId: evaluation.id, kinds, replaceExisting } });
      setEvaluation(previous => previous?.id === evaluation.id ? {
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
    } catch {
      if (!replaceExisting) {
        setReplaceKinds(kinds);
        setDocumentNotice('Existing generated content is protected. Choose Replace only to explicitly replace saved edits.');
      } else setDocumentNotice('Generated Documents could not be replaced. Existing content remains unchanged.');
    } finally { setDocumentBusy(false); }
  }

  async function saveDocument(document: GeneratedDocument) {
    if (!evaluation) return;
    const content = documentDrafts[document.id] ?? document.content;
    setDocumentBusy(true);
    try {
      const saved = await invoke<GeneratedDocument>('save_generated_document', { evaluationId: evaluation.id, documentId: document.id, content });
      setEvaluation(previous => previous?.id === evaluation.id ? { ...previous, documents: previous.documents.map(item => item.id === saved.id ? saved : item) } : previous);
      setDocumentDrafts(previous => { const { [document.id]: _, ...remaining } = previous; return remaining; });
      clearQualityReviewPreview();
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

  function textField(key: Exclude<keyof Config, 'dbPort' | 'careerMaterialPaths'>, label: string, placeholder?: string) {
    return <label>{label}<input required={key !== 'passwordEnv' && key !== 'opencodeExecutable'} value={config[key]} placeholder={placeholder}
      autoComplete="off" spellCheck={false}
      onChange={event => setConfig({ ...config, [key]: event.target.value })} /></label>;
  }

  const settings = <section className="glass settings-page" aria-labelledby="settings-title">
    <div className="settings-heading"><div><p className="eyebrow">Settings</p><h2 id="settings-title">Local workspace</h2></div></div>
    <form onSubmit={save}>
      <fieldset disabled={busy || !desktop}><legend>Local directories</legend>
        {textField('repository', 'Obsidian repository', 'C:\\Users\\you\\Career')}
        {textField('workingDirectory', 'OpenCode working directory', 'C:\\Users\\you\\Workspace')}
        {textField('opencodeExecutable', 'OpenCode executable', 'C:\\Users\\you\\AppData\\Roaming\\npm\\node_modules\\opencode-ai\\bin\\opencode.exe')}
        <label>Career-material files<textarea value={config.careerMaterialPaths.join('\n')} placeholder={'C:\\Users\\you\\CV.md\nC:\\Users\\you\\portfolio.pdf'} autoComplete="off" spellCheck={false} onChange={event => setConfig({ ...config, careerMaterialPaths: event.target.value.split(/\r?\n/).map(path => path.trim()).filter(Boolean) })} /></label>
        <p className="helper">One absolute, existing file per line. The saved repository and exact files form the read-only source boundary. They must stay outside the writable working and app-data directories.</p>
        <p className="helper">Use an absolute OpenCode executable path. New settings use this default; leave a legacy blank value to keep using PATH.</p>
      </fieldset>
      <fieldset disabled={busy || !desktop}><legend>Local PostgreSQL</legend>
        <div className="fields">{textField('dbHost', 'Host', '127.0.0.1')}
          <label>Port<input type="number" required min="1" max="65535" value={config.dbPort} onChange={event => setConfig({ ...config, dbPort: Number(event.target.value) })} /></label>
          {textField('dbName', 'Database')}{textField('dbUser', 'User')}
        </div>
        {textField('passwordEnv', 'Password environment variable (optional)', 'JOBFINDER_DB_PASSWORD')}
        <p className="helper">Enter a variable name, never a password or connection URL. Only 127.0.0.1, ::1, or localhost is allowed. Reachability runs SELECT 1; a separate check automatically verifies and applies embedded forward-only migrations.</p>
      </fieldset>
      <div className="actions"><button className="primary" disabled={busy || documentBusy || !desktop} type="submit">Save & check setup</button><span className="helper">Nonsecret settings only</span></div>
    </form>
    <p className="notice" role="status">{notice}</p>
    {savedConfig && <section className="settings-sources" aria-labelledby="sources-title" aria-busy={busy}>
      <p className="eyebrow">Sources</p><h3 id="sources-title">Saved source boundary</h3>
      <p className="source-path"><strong>Obsidian repository</strong><span>{savedConfig.repository}</span></p>
      <h3>Explicit career materials</h3>
      {savedConfig.careerMaterialPaths.length ? <ul className="source-list">{savedConfig.careerMaterialPaths.map(path => <li key={path}>{path}</li>)}</ul> : <p className="helper">No explicit career-material files saved.</p>}
      <button type="button" onClick={() => void checkSources()} disabled={busy || !desktop || savedConfig.careerMaterialPaths.length === 0}>Check selected sources</button>
      {snapshots.length > 0 && <ul className="snapshot-list">{snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul>}
      <p className="helper">Checking reads exact bytes without changing source files. Starting an Evaluation freezes these snapshots with your posting.</p>
    </section>}
    <section className="settings-checks" aria-labelledby="settings-checks-title" aria-busy={busy}>
      <p className="eyebrow">Readiness</p><h3 id="settings-checks-title">Saved settings checks</h3>
      <ul className="diagnostics">{diagnostics.map(item => <li key={item.id}>
        <div className="diagnostic-heading"><h3>{({ configuration: 'Configuration', opencode: 'OpenCode', postgres: 'PostgreSQL', migrations: 'Migrations' } as Record<string, string>)[item.id] ?? item.id}</h3><span className={`status ${item.status}`}>{item.status}</span></div>
        <p>{item.message}</p>
      </li>)}</ul>
      <button type="button" onClick={() => void check()} disabled={busy || !desktop}>{busy ? 'Checking...' : 'Check saved settings'}</button>
    </section>
  </section>;

  const historyPage = <section className="glass history-page" aria-labelledby="history-title" aria-busy={evalBusy}>
    <div className="section-heading"><div><p className="eyebrow">Local history</p><h2 id="history-title">Evaluation history</h2></div><button type="button" onClick={() => void refreshHistory()} disabled={evalBusy || !desktop || !savedConfig}>Refresh</button></div>
    {!savedConfig ? <p className="helper">Save settings to access local Evaluation history.</p> : historyNotice ? <p className="history-notice" role="status">{historyNotice}</p> : history.length ? <ol className="history-list">{history.map(item => <li key={item.id}>
      <button type="button" className={evaluation?.id === item.id ? 'history-entry selected' : 'history-entry'} onClick={() => void selectEvaluation(item.id)} disabled={evalBusy || documentBusy} aria-pressed={evaluation?.id === item.id}>
        <span className="history-title">{item.title || `Evaluation ${item.id}`}</span><span className={`status ${item.lifecycle}`}>{item.lifecycle}</span>
        <small>{new Date(item.createdAt).toLocaleString()}</small>
        {item.score !== null && item.recommendation && <span className="history-score">{item.score}/100 - {item.recommendation}</span>}
      </button>
    </li>)}</ol> : <p className="helper">No Evaluations saved yet. Start with a new brief.</p>}
  </section>;

  const report = evaluation?.acceptedReport;
  const evaluationReviewReady = Boolean(evaluation?.lifecycle === 'accepted' && evaluation.acceptedRunId
    && evaluation.runs.some(run => run.id === evaluation.acceptedRunId && run.purpose === 'evaluation'));
  const documentReviewReady = (document: GeneratedDocument) => Boolean(!(document.id in documentDrafts) && document.generationRunId
    && evaluation?.runs.some(run => run.id === document.generationRunId && run.purpose === 'document_generation'));

  return <div className="shell">
    <header>
      <a className="brand" href="#main"><span aria-hidden="true">JF</span> jobFinder</a>
      <div className="header-actions">
        <button type="button" onClick={() => setView('history')}>Evaluation history</button>
        {report && <button className="primary" type="button" onClick={startAnotherEvaluation} disabled={evalBusy || documentBusy}>Evaluate another job posting</button>}
        <button className="settings-button" type="button" onClick={() => setView('settings')} aria-label="Open settings" title="Settings"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9.67 2.76h4.66l.48 2.22c.65.27 1.26.63 1.81 1.08l2.17-.68 2.33 4.04-1.69 1.5c.07.37.1.73.1 1.08s-.03.71-.1 1.08l1.69 1.5-2.33 4.04-2.17-.68c-.55.45-1.16.81-1.81 1.08l-.48 2.22H9.67l-.48-2.22a8.15 8.15 0 0 1-1.81-1.08l-2.17.68-2.33-4.04 1.69-1.5a6.4 6.4 0 0 1 0-2.16l-1.69-1.5 2.33-4.04 2.17.68a8.15 8.15 0 0 1 1.81-1.08l.48-2.22Z"/><circle cx="12" cy="12" r="3.2"/></svg><span>Settings</span></button>
        {view !== 'evaluation' && <button type="button" onClick={() => setView('evaluation')}>Back to jobFinder</button>}
      </div>
    </header>
    <main id="main">
      {view === 'settings' ? settings : view === 'history' ? historyPage : report && evaluation ? <section className="glass recommendation" aria-labelledby="recommendation-title">
        <div className="score-block"><div className="score">{report.score}<small>/100</small></div>
           <div><p className="eyebrow">Recommendation</p><h2 id="recommendation-title">{report.recommendation}</h2></div></div>
        <h3>Criteria &amp; traceable evidence</h3>
        <ul className="criteria">{report.criteria.map((criterion, index) => <li key={index} className="criterion">
          <div className="diagnostic-heading"><h3>{criterion.title} - {criterion.weight}%</h3><span className={`status ${criterion.status === 'meets' ? 'ready' : criterion.status === 'unknown' ? 'missing' : 'invalid'}`}>{criterion.status.replace('_', ' ')}</span></div>
          <p>{criterion.rationale}</p>
          {criterion.evidence.length ? <ul className="evidence-list">{criterion.evidence.map((item, position) => <li key={position}>
            <small>{item.kind === 'local' ? 'LOCAL' : 'EXTERNAL'} - {item.source}</small>
            {item.excerpt && <blockquote>{item.excerpt}</blockquote>}
            {item.url && <a href={item.url}>{item.url}</a>}
          </li>)}</ul> : <p className="helper">Unknown: no supporting excerpt available. This is not negative evidence.</p>}
        </li>)}</ul>
        {[['Strengths', report.strengths], ['Gaps', report.gaps], ['Uncertainty', report.uncertainty], ['Conflicts', report.conflicts], ['Actions', report.actions]].map(([heading, items]) => (
          (items as string[]).length > 0 && <div key={heading as string}><h3>{heading}</h3>
            <ul className="source-list">{(items as string[]).map(item => <li key={item}>{item}</li>)}</ul></div>
        ))}
        {report.sources.length > 0 && <div><h3>Linked sources</h3>
          <ul className="source-list">{report.sources.map(source => <li key={source.url}><a href={source.url}>{source.title}</a></li>)}</ul></div>}
        <section className="generated-documents" aria-label="Generated documents"><h3>Proposed documents</h3>
          <p className="helper">Create editable documents from this recommendation.</p>
          <div className="actions"><button type="button" onClick={() => void generateDocuments(['cv'])} disabled={!desktop || documentBusy}>Generate CV</button>
            <button type="button" onClick={() => void generateDocuments(['cover_letter'])} disabled={!desktop || documentBusy}>Generate cover letter</button>
            <button type="button" onClick={() => void generateDocuments(['cv', 'cover_letter'])} disabled={!desktop || documentBusy}>Generate both</button></div>
          {replaceKinds.length > 0 && <div className="document-replace"><p className="history-notice" role="status">{documentNotice}</p>
            <button type="button" onClick={() => void generateDocuments(replaceKinds, true)} disabled={!desktop || documentBusy}>Replace {replaceKinds.length === 2 ? 'both' : documentName(replaceKinds[0])}</button></div>}
          {documentNotice && replaceKinds.length === 0 && <p className="helper" role="status">{documentNotice}</p>}
          {evaluation.documents.map(document => {
            const draft = documentDrafts[document.id] ?? document.content;
            const editing = document.id in documentDrafts;
            const label = documentName(document.kind);
            return <section className="generated-document" key={document.id}><label>{label}<textarea value={draft} onChange={event => { clearQualityReviewPreview(); setReviewNotice(''); setDocumentDrafts(previous => ({ ...previous, [document.id]: event.target.value })); }} /></label>
              <p className="helper">{editing ? 'Editing unsaved changes.' : document.content === document.generatedContent ? 'Original generated version.' : 'Saved edit; original generated version retained.'}</p>
              <div className="actions"><button type="button" onClick={() => void saveDocument(document)} disabled={!desktop || documentBusy || !editing}>Save {label}</button>
                <button type="button" onClick={() => void copyDocument(document)} disabled={!desktop}>Copy {label}</button></div>
            </section>;
          })}
        </section>
        <section className="generated-documents" aria-labelledby="quality-review-title">
          <h3 id="quality-review-title">Quality Review</h3>
          <p className="helper">Record a human assessment against the retained Evaluation or a saved Generated Document.</p>
          <div className="actions"><button type="button" onClick={() => selectQualityReviewTarget({ kind: 'evaluation' })} disabled={!desktop || documentBusy || reviewBusy || !evaluationReviewReady} aria-pressed={reviewTarget?.kind === 'evaluation'}>Review Evaluation</button></div>
          {!evaluationReviewReady && <p className="helper">Evaluation review is unavailable because its accepted Run provenance is incomplete.</p>}
          {evaluation.documents.map(document => {
            const ready = documentReviewReady(document);
            const label = documentName(document.kind);
            return <div key={document.id}>
              <div className="actions"><button type="button" onClick={() => selectQualityReviewTarget({ kind: 'generatedDocument', documentId: document.id })} disabled={!desktop || documentBusy || reviewBusy || !ready} aria-pressed={reviewTarget?.kind === 'generatedDocument' && reviewTarget.documentId === document.id}>Review {label}</button></div>
              {!ready && <p className="helper">{document.id in documentDrafts ? `Save ${label} edits before reviewing it.` : `${label} review is unavailable because its original generation provenance is incomplete.`}</p>}
            </div>;
          })}
          {reviewTarget && <form onSubmit={event => { event.preventDefault(); void previewQualityReview(); }}>
            <fieldset disabled={!desktop || documentBusy || reviewBusy}><legend>Assessment</legend>
              <p className="helper">Reviewing {reviewTarget.kind === 'evaluation' ? 'the accepted Evaluation.' : 'the selected saved Generated Document.'}</p>
              <div className="fields">
                <label>Factuality score (1-5)<input type="number" min="1" max="5" required value={reviewScores.factuality} onChange={event => setQualityReviewScore('factuality', event.target.value)} /></label>
                <label>Evidence support score (1-5)<input type="number" min="1" max="5" required value={reviewScores.evidenceSupport} onChange={event => setQualityReviewScore('evidenceSupport', event.target.value)} /></label>
                <label>Job relevance score (1-5)<input type="number" min="1" max="5" required value={reviewScores.jobRelevance} onChange={event => setQualityReviewScore('jobRelevance', event.target.value)} /></label>
                <label>Usability score (1-5)<input type="number" min="1" max="5" required value={reviewScores.usability} onChange={event => setQualityReviewScore('usability', event.target.value)} /></label>
              </div>
              <label>Verdict<input required maxLength={4096} value={reviewVerdict} onChange={event => { clearQualityReviewPreview(); setReviewNotice(''); setReviewVerdict(event.target.value); }} /></label>
              <label>Notes (optional)<textarea maxLength={65536} value={reviewNotes} onChange={event => { clearQualityReviewPreview(); setReviewNotice(''); setReviewNotes(event.target.value); }} /></label>
              <div className="actions"><button className="primary" type="submit">Preview Quality Review</button></div>
            </fieldset>
          </form>}
          {reviewNotice && <p className="helper" role="status">{reviewNotice}</p>}
          {reviewPreview && <section className="generated-document" aria-label="Quality Review preview">
            <p className="notice" role="status">Preview only. No files have been written.</p>
            <p className="source-path"><strong>Record path</strong><span>{reviewPreview.recordPath}</span></p>
            <p className="source-path"><strong>Index path</strong><span>{reviewPreview.indexPath}</span></p>
            <p className="helper"><strong>Sensitive-data warning:</strong> Quality Review records may contain job-posting, evidence, and generated-document content. Confirm only if the saved repository is appropriate for that data.</p>
            <div className="actions"><button className="primary" type="button" onClick={() => void confirmQualityReview()} disabled={!desktop || reviewBusy}>Confirm Quality Review</button>
              <button type="button" onClick={cancelQualityReviewPreview} disabled={reviewBusy}>Cancel preview</button></div>
          </section>}
        </section>
      </section> : <section className="glass evaluation" aria-labelledby="evaluation-title" aria-busy={evalBusy || busy}>
        {evaluation && <section className="selected-evaluation" aria-label="Selected Evaluation"><p className="eyebrow">Selected Evaluation</p><h3>{evaluation.lifecycle}</h3><pre>{evaluation.posting}</pre></section>}
        <p className="eyebrow">New brief</p><h2 id="evaluation-title">Evaluate one posting</h2>
        <label>Job posting<textarea value={posting} placeholder="Paste the job posting text here"
          autoComplete="off" spellCheck={false} onChange={event => setPosting(event.target.value)} /></label>
        <label>Evaluation prompt<select value={promptVersion} onChange={event => setPromptVersion(event.target.value as typeof promptVersion)}>
          <option value="evaluation.v1">Control: read frozen files</option>
          <option value="evaluation.v2">Variant: inline frozen context</option>
        </select></label>
        <div className="fields">
          <label>Model (optional)<input value={model} placeholder="provider/model" autoComplete="off" spellCheck={false} onChange={event => setModel(event.target.value)} /></label>
          <label>Effort variant (optional)<input value={variant} placeholder="minimal, high, max" autoComplete="off" spellCheck={false} onChange={event => setVariant(event.target.value)} /></label>
          <label>Timeout (seconds, optional)<input type="number" min="1" step="1" value={timeoutMs ? String(Number(timeoutMs) / 1000) : ''} onChange={event => setTimeoutMs(event.target.value ? String(Number(event.target.value) * 1000) : '')} /></label>
        </div>
        <p className="helper">Blank values retain the configured OpenCode model and effort with no timeout. A timeout cancels the whole model run after the selected limit.</p>
        <div className="actions"><button className="primary" type="button" onClick={() => void startEvaluation()} disabled={busy || evalBusy || documentBusy || !desktop || !posting.trim() || !savedConfig || savedConfig.careerMaterialPaths.length === 0}>{evalBusy ? 'Evaluating...' : 'Start Evaluation'}</button>
          {evalBusy && <button type="button" onClick={() => void cancelEvaluation()} disabled={!desktop}>Cancel active Run</button>}
          {!evalBusy && evaluation?.runs.length ? <button type="button" onClick={() => void retryEvaluation()} disabled={!desktop || documentBusy}>Retry latest Run</button> : null}
          <span className="helper">Uses the saved source boundary only. Missing Evidence is reported as unknown, never as negative.</span></div>
        <p className="notice" role="status">{evalNotice}</p>
        {evaluation && <section aria-label="Evaluation source snapshots"><h3>Frozen source context</h3>
          {evaluation.snapshots.length ? <ul className="snapshot-list">{evaluation.snapshots.map(item => <li key={item.sourcePath}>{item.sourcePath.split(/[\\/]/).pop()} - {item.byteLength} bytes</li>)}</ul> : <p className="helper">This Evaluation contains no frozen source snapshots.</p>}
        </section>}
        {runEvents.length > 0 && <ul className="run-events" aria-label="Run lifecycle">{runEvents.map((event, index) => <li key={index}><span className="badge">{event.type}</span>{event.activity && ` ${event.activity}`}{event.outcome && ` - ${event.outcome}`}{event.lifecycle && ` (${event.lifecycle})`}</li>)}</ul>}
        {evaluation?.runs.length ? <section aria-label="Run history"><h3>Runs</h3><ul className="run-events">{evaluation.runs.map(run => <li key={run.id}>
          <span className="badge">{run.lifecycle}</span> Run {run.id}{run.priorRunId ? ` retries Run ${run.priorRunId}` : ''} - {run.model} - {run.effort}
          {run.diagnostics?.map(diagnostic => <pre key={diagnostic.position}><small>{diagnostic.kind}</small>{'\n'}{new TextDecoder().decode(new Uint8Array(diagnostic.content))}</pre>)}
        </li>)}</ul></section> : null}
      </section>}
    </main>
    <footer>Private by boundary. Local by design.<span>Windows-first - Read-only sources</span></footer>
  </div>;
}
