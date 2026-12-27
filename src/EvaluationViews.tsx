import { useEffect, useId, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import type { Criterion, Report, Run } from './App';
import './EvaluationViews.css';
import './SplitWorkspace.css';

export type DesignScreen = 'index' | 'start' | 'review' | 'breakdown' | 'evidence';
const resultLabels: Record<string, string> = { meets: 'Meets', partially_meets: 'Partially meets', unknown: 'Unknown', misses: 'Misses', conflicts: 'Conflicts' };
const verdictLabels = { have: 'Have', partially_have: 'Partially have', have_not: 'Have not' };

export function DesignShell({ screen, onNavigate, onSettings, onHistory, sample = false, status, children }: {
  screen: DesignScreen; onNavigate: (screen: DesignScreen) => void; onSettings?: () => void; onHistory?: () => void; sample?: boolean; status?: ReactNode; children: ReactNode;
}) {
  const targets = { start: 'start', review: 'start', breakdown: 'review', evidence: 'breakdown', index: 'start' } as const;
  const labels = { start: '', review: 'New evaluation', breakdown: '← Evaluation overview', evidence: '← All requirements', index: '' };
  const link = (target: DesignScreen) => sample ? `?design=${target}` : '#main';
  return <div className={`design-shell design-${screen}`}>
    <div className="wrap">
      {screen !== 'index' && <header className="glass"><a className="brand" href={link('start')} onClick={event => { event.preventDefault(); onNavigate('start'); }}><span className="mark">JF</span>jobFinder</a>
        {screen === 'start' ? <nav aria-label="Workspace">{status}<button className="btn" onClick={onSettings}>Settings</button><button className="btn" aria-label="Local History" onClick={onHistory}>Local history</button><span className="workspace">Local workspace</span></nav>
          : <nav aria-label="Workspace">{status}<a className={screen === 'review' ? 'link' : 'btn'} href={link(targets[screen])} onClick={event => { event.preventDefault(); onNavigate(targets[screen]); }}>{labels[screen]}</a></nav>}
      </header>}
      {children}
      {screen !== 'index' && <footer className="foot"><span>{screen === 'start' ? 'jobFinder' : sample && screen === 'evidence' ? 'jobFinder · Saved statements reproduced from your reference' : 'jobFinder · Read-only sources'}</span>
        {sample ? <a href={link('index')} onClick={event => { event.preventDefault(); onNavigate('index'); }}>{screen === 'start' ? 'View all redesigned screens' : 'All redesigned screens'}</a> : <span>Windows-first · Local workspace</span>}
      </footer>}
    </div>
  </div>;
}

export function StartView({ posting, onPosting, onPostingBlur, onSubmit, canStart, running = false, onCancel, canCancel = false, runInfo, children }: {
  posting: string; onPosting: (posting: string) => void; onPostingBlur?: () => void; onSubmit: () => void; canStart: boolean; running?: boolean; onCancel?: () => void; canCancel?: boolean; runInfo?: ReactNode; children?: ReactNode;
}) {
  return <main id="main" tabIndex={-1}>
    <div className="layout"><form className="posting glass" aria-busy={running} onSubmit={event => { event.preventDefault(); if (canStart) onSubmit(); }}>
      <label htmlFor="posting">Evaluate one posting</label>
      <textarea id="posting" aria-label="Job posting" placeholder="Paste the job posting text here…" required value={posting} onChange={event => onPosting(event.target.value)} onBlur={onPostingBlur} autoComplete="off" spellCheck={false} />
      <div className="form-bottom"><div className="actions"><button className="btn primary" disabled={!canStart} aria-label={running ? 'Evaluating...' : 'Start Evaluation'}>{running ? 'Evaluating…' : 'Start evaluation'} <span aria-hidden="true">↗</span></button>{running && onCancel && <button className="btn" type="button" onClick={onCancel} disabled={!canCancel}>Cancel active Run</button>}</div><p className="hint" /></div>
      {runInfo && <div className="legacy-content">{runInfo}</div>}
      {children}
    </form><aside className="side glass"><h2>From posting to perspective</h2>
      <div className="step"><span className="num">01</span><div><strong>Add the opportunity</strong><p>Paste the full posting, including its requirements.</p></div></div>
      <div className="step"><span className="num">02</span><div><strong>Compare your experience</strong><p>Evaluate against your saved sources and corrections.</p></div></div>
      <div className="step"><span className="num">03</span><div><strong>Look beyond the score</strong><p>See what matches and where more evidence is needed.</p></div></div><div className="safe">Windows-first · Read-only sources</div>
    </aside></div>
  </main>;
}

const splitTasks = ['Evaluate', 'Documents'] as const;
export type SplitTask = typeof splitTasks[number];

export function SplitWorkspace({
  posting, onPosting, onPostingBlur, onSubmit, canStart, running, onCancel, canCancel,
  task, onTask, sources, settings, readiness, onSettings, onManageSources, onHistory, onNew,
  documents, documentsBusy, status, notice, runInfo, children,
}: {
  posting: string; onPosting: (posting: string) => void; onPostingBlur: () => void;
  onSubmit: () => void; canStart: boolean; running: boolean; onCancel: () => void; canCancel: boolean;
  task: SplitTask; onTask: (task: SplitTask) => void;
  sources: { path: string; primary?: 'English' | 'German' }[];
  settings: ReactNode; readiness: ReactNode; onSettings: () => void; onManageSources: () => void; onHistory: () => void; onNew: () => void;
  documents: ReactNode; documentsBusy: boolean; status: ReactNode; notice: string; runInfo: ReactNode; children?: ReactNode;
}) {
  const id = useId();
  const startButton = useRef<HTMLButtonElement>(null);
  const announcement = useRef<HTMLParagraphElement>(null);

  useEffect(() => {
    const active = document.activeElement;
    if (notice && (active === document.body || (active === startButton.current && startButton.current?.disabled))) {
      announcement.current?.focus();
    }
  }, [notice]);

  return <div className="split-workspace">
    <header className="split-header">
      <a className="split-brand" href="#main" onClick={event => { event.preventDefault(); onNew(); }}><span aria-hidden="true">jf</span>jobFinder</a>
      <nav aria-label="Workspace">
        <button className="split-button" type="button" aria-label="Local History" onClick={onHistory}>History</button>
        <button className="split-button" type="button" onClick={onSettings}>Settings</button>
      </nav>
    </header>
    <main className="split-main" id="main" tabIndex={-1}>
      <h1>New application</h1>
      <div className="split-editor">
        <form className="split-card split-posting" id={`${id}-form`} aria-busy={running}
          onSubmit={event => { event.preventDefault(); if (canStart) onSubmit(); }}>
          <div className="split-posting-bar">
            <label htmlFor="posting">Job posting</label>
            <small>{posting.length.toLocaleString()} {posting.length === 1 ? 'character' : 'characters'}</small>
          </div>
          <textarea id="posting" placeholder="Paste a job posting here…" required value={posting}
            onChange={event => onPosting(event.target.value)} onBlur={onPostingBlur} autoComplete="off" spellCheck={false} />
        </form>
        <div className="split-status">{status}</div>
      </div>
      <aside className="split-card split-tasks" aria-label="Application tasks">
        <div className="split-activity">
          <p ref={announcement} className="split-notice" role="status" tabIndex={-1}>{notice}</p>
          {running && <>
            {runInfo}
            <button type="button" className="split-button split-secondary" onClick={onCancel} disabled={!canCancel}>Cancel active Run</button>
          </>}
        </div>
        <div className="split-tabs" role="tablist" aria-label="Application task" onKeyDown={event => {
          const index = event.key === 'Home' ? 0 : event.key === 'End' ? 1
            : event.key === 'ArrowLeft' || event.key === 'ArrowRight' ? 1 - splitTasks.indexOf(task) : -1;
          if (index < 0) return;
          event.preventDefault();
          event.currentTarget.querySelectorAll('button')[index].focus();
          onTask(splitTasks[index]);
        }}>
          {splitTasks.map((name, index) => <button className="split-button" key={name} type="button" role="tab" id={`${id}-tab-${index}`}
            aria-controls={`${id}-panel-${index}`} aria-selected={task === name} tabIndex={task === name ? 0 : -1}
            onClick={event => { event.currentTarget.focus(); onTask(name); }}>{name}</button>)}
        </div>
        <div className="split-evaluate" id={`${id}-panel-0`} role="tabpanel" aria-labelledby={`${id}-tab-0`} hidden={task !== 'Evaluate'}>
          <h2>Compare with</h2>
          {sources.length ? <ul className="split-sources" role="list">{sources.map(({ path, primary }, index) => <li key={path}>
            <span className="split-source-icon" aria-hidden="true">{primary ? 'CV' : String(index + 1).padStart(2, '0')}</span>
            <div><strong title={path}>{path.split(/[\\/]/).pop() || path}</strong>
              <small>{primary ? `${primary} Primary CV` : 'Read-only career material'}</small></div>
          </li>)}</ul> : <p className="split-help">No career materials configured.</p>}
          <details className="split-settings">
            <summary>Evaluation settings</summary>
            {settings}
             <button type="button" className="split-button split-secondary" onClick={onManageSources}>Manage sources</button>
          </details>
          {readiness}
          <button ref={startButton} type="submit" className="split-button split-primary" form={`${id}-form`} disabled={!canStart}>
            {running ? 'Evaluating…' : 'Start Evaluation'} <span aria-hidden="true">→</span>
          </button>
          {documentsBusy && <p className="split-help" role="status">Document work is in progress. Switch to Documents to view its status or cancel.</p>}
        </div>
        <div className="split-documents" id={`${id}-panel-1`} role="tabpanel" aria-labelledby={`${id}-tab-1`} hidden={task !== 'Documents'}>
          {/* Mount the dialogs only on their active tab; the authoring hook owns the drafts. */}
          {task === 'Documents' && documents}
        </div>
      </aside>
      {children && <div className="split-context">{children}</div>}
    </main>
  </div>;
}

function DecisionMethod({ evidence = false }: { evidence?: boolean }) {
  return <details className={`method${evidence ? ' glass' : ''}`} open={evidence || undefined}><summary>How are these results decided?</summary>
    <p>The evaluator compares each requirement by meaning with passages from your CV / career materials and your saved corrections. Equivalent wording can support “Meets”; related but incomplete evidence can support “Partially meets”. An explicit shortfall is “Misses”, contradictory evidence is “Conflicts”, and insufficient evidence is “Unknown”. Your confirmations and exact saved answers take priority; high-confidence equivalent saved corrections are also applied.</p>
    <p>{evidence ? 'The excerpts below help you review the decision. Previews are selected by matching words, not a separate assessment. The evaluator records a verdict for the full cited passage; it does not identify exactly which part of a requirement is missing.' : 'Excerpts help you review the decision. Previews are selected by matching words, not a separate assessment. The verdict applies to the full cited passage; it does not identify exactly which part of a requirement is missing.'}</p>
  </details>;
}

export function ReportView({ screen, report, run, lifecycle, selectedCriterion, onCriterion, onNavigate, renderControls, renderEvidence, reviewed, sample = false, onQualification, children }: {
  screen: 'review' | 'breakdown' | 'evidence'; report: Report; run?: Run; lifecycle: string; selectedCriterion: number;
  onCriterion: (index: number) => void; onNavigate: (screen: DesignScreen) => void;
  renderControls: (title: string, heading: string, suggestion?: Criterion['suggestion']) => ReactNode;
  renderEvidence: (criterion: Criterion) => ReactNode; reviewed: number; sample?: boolean;
  onQualification: (statement: string) => void; children?: ReactNode;
}) {
  const [filter, setFilter] = useState('all');
  const [expanded, setExpanded] = useState<number[]>([]);
  const rowsId = useId();
  const criterion = report.criteria[selectedCriterion];
  const visible = report.criteria.map((item, index) => ({ item, index })).filter(({ item }) => filter === 'all' || item.status === filter);
  const allExpanded = visible.length > 0 && visible.every(({ index }) => expanded.includes(index));
  const number = String(selectedCriterion + 1).padStart(2, '0');
  useEffect(() => { setFilter('all'); setExpanded([]); }, [report]);
  const supporting = criterion?.qualification?.supportingQualifications ?? (criterion?.qualification?.statement ? [{ statement: criterion.qualification.statement, verdict: criterion.qualification.verdict }] : []);
  return <main id="main" tabIndex={-1} aria-label="Accepted report">
    {screen === 'review' && <>
      <div className="top"><div><p className="eyebrow">{`Evaluation · Run ${run?.id ?? '—'}`}</p><h1>Your experience, in focus.</h1></div><span className="run">{`${lifecycle[0]?.toUpperCase()}${lifecycle.slice(1)} · ${run?.model ?? '—'} · ${run?.effort ?? '—'}`}</span></div>
      <div className="layout"><aside className="score glass"><p className="eyebrow">Recommendation</p><div className="dial" style={{ '--score': `${report.score}%` } as CSSProperties} role="img" aria-label={`Match score: ${report.score} out of 100`}><div className="value"><strong>{report.score}</strong><span>OUT OF 100</span></div></div>
        <h2>{report.recommendation}</h2><p>A starting point for reviewing the evidence, not a final decision.</p><a className="link" href="#requirements" onClick={event => { event.preventDefault(); onNavigate('breakdown'); }}>Requirements &amp; why they match ↗</a>
        <small>{sample ? <>Supplied example result.<br />Your review selections are saved locally; the example score remains unchanged.</> : <>Review the evidence, then confirm your experience. Recalculate to save your choices in a new Run.</>}</small>
      </aside><section className="panel glass"><div className="panel-head"><p className="eyebrow">Review your fit</p><h2>What’s clear. What needs context.</h2><p>Confirm your experience where the available evidence is incomplete.</p></div>
        {report.strengths.length > 0 && <section className="strengths"><h3>Established strengths</h3>{report.strengths.map(text => <div className="strength finding" key={text}><span className="check" aria-hidden="true">✓</span><span className="finding-text">{text}</span>{!sample && renderControls(text, 'strength')}</div>)}</section>}
        <section><div className="section-head"><h3>Needs your confirmation</h3><span aria-live="polite">{reviewed} of {report.uncertainty.length} reviewed</span></div>
          {report.uncertainty.map(text => <div className="requirement" key={text}><p>{text}</p>{renderControls(text, 'Uncertainty')}</div>)}
          {!report.uncertainty.length && <p>No requirements need confirmation.</p>}
        </section>
        {(['gaps', 'conflicts'] as const).map(key => report[key].length > 0 && <section className="report-notes" key={key}><h3>{key[0].toUpperCase() + key.slice(1)}</h3>{report[key].map(text => <div className="requirement finding" key={text}><p className="finding-text">{text}</p>{!sample && key === 'gaps' && renderControls(text, 'gap')}</div>)}</section>)}
        {sample && <p className="notice">12 of the 13 requirement texts are visible across the supplied screenshots. The unseen requirement is not reproduced here.</p>}
      </section></div>
    </>}
    {screen === 'breakdown' && <>
      <div className="top"><div><p className="eyebrow">Evidence explorer · Run {run?.id ?? '—'}</p><h1>Requirements &amp; why they match</h1><p>Each percentage is a requirement’s share of the overall score—not the evaluator’s confidence. Meets earns full points; partially meets earns half.</p></div><div className="mini-score glass"><strong>{report.score}<span>/100</span></strong><span>Overall score<br />{report.recommendation}</span></div></div>
      <section className="panel glass"><div className="toolbar"><div className="tabs" role="group" aria-label="Filter requirement results">
        {[['all', sample ? 'All shown' : 'All'], ['partially_meets', 'Partial'], ['meets', 'Meets'], ['unknown', 'Unknown'], ['misses', 'Misses'], ['conflicts', 'Conflicts']].map(([value, label]) => {
          const count = value === 'all' ? report.criteria.length : report.criteria.filter(item => item.status === value).length;
          return (count > 0 || value === 'all') && <button type="button" key={value} aria-pressed={filter === value} onClick={() => setFilter(value)}>{`${label} · ${count}`}</button>;
        })}
      </div><button className="btn" type="button" aria-controls={rowsId} aria-expanded={allExpanded} disabled={!visible.length} onClick={() => setExpanded(previous => allExpanded ? previous.filter(index => !visible.some(row => row.index === index)) : [...new Set([...previous, ...visible.map(row => row.index)])])}>{allExpanded ? 'Collapse all shown' : 'Expand all shown'}</button></div>
      <DecisionMethod /><div className="columns"><span>Requirement</span><span>Weight &nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; Result</span></div>
      <div id={rowsId}>{report.criteria.map((item, index) => <details className="row" key={index} hidden={filter !== 'all' && item.status !== filter} open={expanded.includes(index)} onToggle={event => {
        const open = event.currentTarget.open;
        setExpanded(previous => open ? previous.includes(index) ? previous : [...previous, index] : previous.filter(value => value !== index));
      }}><summary><span className="chev" aria-hidden="true">›</span><span className="title">{item.title}</span><span className="weight" aria-label={`${item.weight} percent of overall score`}>{item.weight}</span><span className={`badge ${item.status}`}>{resultLabels[item.status] ?? item.status}</span></summary>
        <div className="row-body"><p>{sample ? index === 0 ? 'Your verified saved statements establish part of this requirement. Their original saved verdicts have not changed.' : 'The supplied screenshot shows this verdict and weight. Its supporting excerpt is not visible in the reference.' : criterionExplanation(item)}</p>
          <div className="contribution"><div className="track" aria-hidden="true"><div className="fill" style={{ width: `${item.status === 'meets' ? 100 : item.status === 'partially_meets' ? 50 : 0}%` }} /></div><span>{item.weight * (item.status === 'meets' ? 1 : item.status === 'partially_meets' ? .5 : 0)} / {item.weight} possible points</span></div>
          {(!sample || index === 0) && <a className="btn" href="#evidence" onClick={event => { event.preventDefault(); onCriterion(index); }}>Review {item.qualification ? 'saved ' : ''}evidence ↗</a>}
        </div>
      </details>)}</div>
      <p className="note">{sample ? 'Showing the 6 requirements visible in this screenshot · 13 in the supplied evaluation. Unseen evidence is not reconstructed.' : `${report.criteria.length} requirements in this Evaluation. Unknown means insufficient evidence, not a missing qualification.`}</p>
      </section>
    </>}
    {screen === 'evidence' && criterion && <>
      <div className="top"><p className="eyebrow">Evidence explorer · Requirement {number}</p><h1>The evidence behind the match.</h1><p>Review the saved statements and add your own context.</p></div><DecisionMethod evidence />
      <div className="layout"><section className="panel glass"><div className="requirement-head"><div className="metadata"><p className="eyebrow">{`Requirement ${number} · ${criterion.weight}% of overall score`}</p><span className={`badge ${criterion.status}`}>{resultLabels[criterion.status] ?? criterion.status}</span></div><h2>{criterion.title}</h2>
        {criterion.qualification && (sample ? <span className="saved">Saved correction</span> : <button type="button" className="saved" onClick={() => onQualification(criterion.qualification!.statement ?? criterion.title)}>{criterion.qualification.source === 'remembered' ? 'Saved correction' : 'confirmed by you'}</button>)}
      </div>
      {supporting.length > 0 && <><h3>Saved supporting statements</h3>{supporting.map(item => <div className="evidence" key={item.statement}><blockquote>{sample ? `“${item.statement}”` : <button type="button" className="statement" title="View this stored qualification" onClick={() => onQualification(item.statement)}>{`“${item.statement}”`}</button>}</blockquote><span>{verdictLabels[item.verdict]}</span></div>)}</>}
      {!sample && <div className="evidence-context">{renderEvidence(criterion)}</div>}
      <section className="correction"><h3>How does this reflect your experience?</h3>{renderControls(criterion.title, 'Review saved match')}</section>
      </section></div>
    </>}
    {children}
  </main>;
}

export function criterionExplanation(criterion: Criterion) {
  if (criterion.qualification) {
    if (criterion.qualification.supportingQualifications?.length) return `Your verified saved statements establish ${criterion.status === 'meets' ? 'the whole requirement together' : 'part of this requirement'}. Their original saved verdicts have not changed.`;
    if (criterion.qualification.matchKind === 'semantic') return `Your saved “${verdictLabels[criterion.qualification.verdict]}” correction was matched to this requirement by equivalent meaning, even though the wording differs.`;
    const origin = criterion.qualification.source === 'remembered' ? 'Your saved answer says' : 'You confirmed';
    return `${origin} you ${criterion.qualification.verdict === 'have_not' ? 'do not have' : verdictLabels[criterion.qualification.verdict].toLowerCase()} this qualification. This result is based on your answer.`;
  }
  if (!criterion.rationale.startsWith('Selected career material')) return criterion.rationale;
  return ({ meets: 'The evaluator judged the cited material to show that you meet the whole requirement.', partially_meets: 'The evaluator found related experience, but judged it insufficient to confirm the whole requirement. Check the passage for the skills, scope, or level of experience requested.', misses: 'The evaluator found an explicit statement in the cited material that you do not meet this requirement. Missing information alone does not count as a failure.', conflicts: 'The evaluator found contradictory evidence about this requirement, so it could not give a consistent result.', unknown: 'The evaluator could not find enough clear evidence to decide. This does not mean you lack the qualification.' } as Record<string, string>)[criterion.status] ?? criterion.rationale;
}

export function DesignIndex({ onNavigate }: { onNavigate: (screen: DesignScreen) => void }) {
  return <main><p className="eyebrow">jobFinder · Glass refresh</p><h1>Four screens. One clearer experience.</h1><p>Translucent layers, luminous borders, and a calmer hierarchy. Open any screen or follow the evaluation flow from the start.</p><div className="screens">
    {([
      ['review', '01 · requirements.png', 'Evaluation review ↗', 'The recommendation, established strengths, and experience confirmations.'],
      ['start', '02 · Start_page.png', 'Start an evaluation ↗', 'A focused posting input with a simple guide to the evaluation flow.'],
      ['breakdown', '03 · why_they_match_00.png', 'Requirement breakdown ↗', 'Filter verdicts and expand requirements to inspect their score contribution.'],
      ['evidence', '04 · why_they_match_01.png', 'Saved match evidence ↗', 'Readable supporting statements, scoring context, and locally saved answers.'],
    ] as const).map(([screen, label, title, text]) => <a className="screen" key={screen} href={`?design=${screen}`} onClick={event => { event.preventDefault(); onNavigate(screen); }}><small>{label}</small><h2>{title}</h2><p>{text}</p></a>)}
  </div><footer>Interactive design previews · Example results are reproduced from your screenshots. These files do not run a live job evaluator.</footer></main>;
}
