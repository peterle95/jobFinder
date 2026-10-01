import { useEffect, useRef, useState, type FormEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import './CvWorkspace.css';

type Fact = { id: string; kind: string; statement: string; start: string | null; end: string | null; ongoing: boolean; reuse: boolean; replaces: string[] };
type Finding = { key: string; category: string; priority: string; excerpt: string; relatedText: string; reason: string; action: string; target: string };
type Workspace = { language: string; facts: Fact[]; dismissed: string[]; revision: number; review: { content: string; reportRunId: string | null; findings: Finding[]; stale: boolean } | null };
type Response = { workspace: Workspace; reusable: Fact[]; rewrite: string | null };
type Action = { action: 'load' } | { action: 'saveFacts'; language: string; facts: Fact[] }
  | { action: 'review'; content: string } | { action: 'dismiss'; key: string; dismissed: boolean }
  | { action: 'forget'; id: string } | { action: 'rewrite'; content: string; selected: string; start: number; end: number; instruction: string };
export type CvSelection = { start: number; end: number; text: string };
const blank = (): Fact => ({ id: crypto.randomUUID(), kind: 'other', statement: '', start: null, end: null, ongoing: false, reuse: false, replaces: [] });
const kinds = { experience: 'Experience (employment, internship, freelance, project)', achievement: 'Achievement / impact', skill: 'Skill', location: 'Current location', relocation: 'Relocation intent', work_authorization: 'Work authorization', gap: 'Gap explanation', other: 'Other detail' };

export default function CvWorkspace({ evaluationId, reportRunId, content, documentVersion, disabled, onBusyChange, selection, onRewrite, onEdit }: {
  evaluationId: string; reportRunId: string | null; content: string; documentVersion?: string;
  disabled: boolean; onBusyChange: (busy: boolean) => void; selection: CvSelection | null;
  onRewrite: (selection: CvSelection, replacement: string) => void; onEdit: (excerpt: string) => void;
}) {
  const [state, setState] = useState<Response | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('Loading CV facts…');
  const [fact, setFact] = useState<Fact>(blank);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [instruction, setInstruction] = useState('Make this specific and concise using only supported facts.');
  const [proposal, setProposal] = useState<{ selection: CvSelection; text: string; original: string; reportRunId: string | null; facts: string } | null>(null);
  const [failedReview, setFailedReview] = useState<string | null>(null);
  const mounted = useRef(true);
  const locked = useRef(false);
  const factInput = useRef<HTMLTextAreaElement>(null);
  const workspace = state?.workspace;
  const review = workspace?.review;
  const stale = !review || review.stale || review.content !== content || review.reportRunId !== reportRunId;
  const blocked = disabled || busy || !workspace;
  const reviewKey = `${workspace?.revision}:${reportRunId}:${content}`;

  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);

  async function perform(action: Action, loading = false): Promise<Response | null> {
    if (locked.current) return null;
    locked.current = true;
    setBusy(true);
    if (!loading) onBusyChange(true);
    try {
      const result = await invoke<Response>('cv_workspace', { request: { evaluationId, revision: workspace?.revision ?? 0, ...action } });
      if (!mounted.current) return null;
      setState(result);
      setNotice(action.action === 'review' ? 'CV Findings checked against the current draft.' : '');
      return result;
    } catch (error) {
      if (mounted.current) {
        const code = typeof error === 'object' && error !== null && 'code' in error ? error.code : '';
        setNotice(code === 'stale_cv' ? 'The CV workspace changed. Reload CV facts and retry.'
          : code === 'unsupported_cv' ? 'The rewrite contained unsupported claims and was rejected. Confirm the missing facts or try another instruction.'
          : 'The CV operation could not complete. Check PostgreSQL / OpenCode and retry. Your draft can still be exported.');
        if (action.action === 'review') setFailedReview(reviewKey);
      }
      return null;
    } finally {
      locked.current = false;
      if (mounted.current) setBusy(false);
      if (!loading) onBusyChange(false);
    }
  }

  useEffect(() => { void perform({ action: 'load' }, true); }, [evaluationId, documentVersion]);

  // Debounce checks of the actual draft; a failed check remains visibly stale until retried.
  useEffect(() => {
    if (!content || !workspace || !stale || busy || disabled || failedReview === reviewKey) return;
    const timeout = window.setTimeout(() => { void perform({ action: 'review', content }); }, 1200);
    return () => window.clearTimeout(timeout);
  }, [content, reportRunId, workspace?.revision, stale, busy, disabled, failedReview]);

  async function saveFacts(facts: Fact[], language = workspace!.language) {
    const saved = await perform({ action: 'saveFacts', language, facts });
    if (saved) { setFailedReview(null); setProposal(null); }
    return saved;
  }

  async function confirmFact(event: FormEvent) {
    event.preventDefault();
    if (!workspace) return;
    const facts = [...workspace.facts.filter(item => item.id !== editingId), { ...fact, statement: fact.statement.trim() }];
    if (await saveFacts(facts)) { setFact(blank()); setEditingId(null); setNotice('CV Fact confirmed. The accepted Evaluation and score are unchanged.'); }
  }

  function resolve(finding: Finding) {
    setFact({ ...blank(), replaces: [finding.excerpt, finding.relatedText].filter(Boolean) });
    setEditingId(null);
    factInput.current?.focus();
  }

  async function suggest() {
    if (!selection?.text || !content.slice(selection.start, selection.end).includes(selection.text)) return;
    const result = await perform({ action: 'rewrite', content, selected: selection.text, start: selection.start, end: selection.end, instruction });
    if (result?.rewrite) setProposal({ selection, text: result.rewrite, original: content, reportRunId, facts: JSON.stringify(workspace?.facts) });
  }

  const findings = review?.findings ?? [];
  return <section className="cv-tools" aria-label="CV facts and findings" aria-busy={busy}>
    <h4>CV facts & language</h4>
    <p className="helper">Confirm details for this CV. Reuse is opt-in; saved facts are offered for review in future CVs. Edits and fact corrections never change the accepted Evaluation or its score.</p>
    <div className="actions">
      <label>Document language<select disabled={blocked} value={workspace?.language ?? 'en'} onChange={event => void saveFacts(workspace!.facts, event.target.value)}><option value="en">English</option><option value="de">Deutsch</option></select></label>
      <button type="button" disabled={busy || disabled} onClick={() => { setFailedReview(null); void perform({ action: 'load' }, true); }}>Reload CV facts</button>
    </div>
    {!!workspace?.facts.length && <ul className="source-list">{workspace.facts.map(item => <li key={item.id}>
      <strong>{kinds[item.kind as keyof typeof kinds]}</strong>: {item.statement}{item.start && ` (${item.start} – ${item.ongoing ? 'present' : item.end})`}
      <span className="helper">{item.reuse ? 'Offered for future reuse' : 'This CV only'}{item.replaces.length > 0 ? ' · explicit correction for this CV' : ''}</span>
      <div className="actions"><button type="button" disabled={blocked} onClick={() => { setFact({ ...item, id: crypto.randomUUID(), reuse: false }); setEditingId(item.id); factInput.current?.focus(); }}>Correct fact</button>
        <button type="button" disabled={blocked} onClick={() => void saveFacts(workspace!.facts.filter(f => f.id !== item.id))}>Remove from this CV</button></div>
    </li>)}</ul>}
    {!!state?.reusable.length && <details><summary>Review reusable CV Facts ({state.reusable.length})</summary><ul className="source-list">{state.reusable.map(item => <li key={item.id}>
      {item.statement}{item.start && ` (${item.start} – ${item.ongoing ? 'present' : item.end})`}
      <div className="actions"><button type="button" disabled={blocked || workspace?.facts.some(f => f.id === item.id)} onClick={() => void saveFacts([...workspace!.facts, { ...item, reuse: false, replaces: [] }])}>Confirm for this CV</button>
        <button type="button" disabled={blocked} onClick={() => void perform({ action: 'forget', id: item.id })}>Stop future reuse</button></div>
    </li>)}</ul></details>}
    <form onSubmit={event => void confirmFact(event)}>
      <fieldset disabled={blocked}><legend>{editingId ? 'Correct a CV Fact' : 'Add a confirmed CV Fact'}</legend>
        <label>Detail type<select value={fact.kind} onChange={event => setFact({ ...fact, kind: event.target.value, start: null, end: null, ongoing: false })}>{Object.entries(kinds).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></label>
        {!!fact.replaces.length && <p className="helper">Your confirmed detail will replace this disputed information for this CV only: {fact.replaces.map(text => <q key={text}>{text} </q>)}</p>}
        <label>Confirmed detail<textarea ref={factInput} required maxLength={8000} value={fact.statement} onChange={event => setFact({ ...fact, statement: event.target.value })} placeholder="Describe what is true, including your actual contribution and any genuine metrics." /></label>
        {fact.kind === 'gap' && <p className="helper">Confirm the gap's exact months and a one-line explanation in your chosen CV language. Generation uses this explanation verbatim.</p>}
        {(fact.kind === 'experience' || fact.kind === 'gap') && <div className="fields">
          <label>Start month<input type="month" required value={fact.start ?? ''} onChange={event => setFact({ ...fact, start: event.target.value })} /></label>
          <label>End month<input type="month" required={!fact.ongoing} disabled={fact.ongoing} value={fact.end ?? ''} min={fact.start ?? undefined} onChange={event => setFact({ ...fact, end: event.target.value })} /></label>
          {fact.kind === 'experience' && <label className="cv-check"><input type="checkbox" checked={fact.ongoing} onChange={event => setFact({ ...fact, ongoing: event.target.checked, end: null })} />Ongoing role</label>}
        </div>}
        <label className="cv-check"><input type="checkbox" checked={fact.reuse} onChange={event => setFact({ ...fact, reuse: event.target.checked })} />Offer this fact for future CVs</label>
        <div className="actions"><button type="submit" disabled={!fact.statement.trim()}>Confirm fact for this CV</button>
          {(editingId || fact.replaces.length > 0) && <button type="button" onClick={() => { setFact(blank()); setEditingId(null); }}>Cancel correction</button>}</div>
      </fieldset>
    </form>
    <div className="section-heading"><h4>CV Findings</h4><button type="button" disabled={blocked} onClick={() => { setFailedReview(null); void perform({ action: 'review', content }); }}>Recheck CV</button></div>
    <p className="helper">{stale ? 'Findings need a check against the current draft and facts.' : 'Findings reflect the current draft.'} OpenCode checks drafts after edits using your configured provider, with the posting, frozen career text, relevant verdicts, and confirmed facts. Findings never block PDF export. Required qualifications appear first.</p>
    {notice && <p role="status">{notice}</p>}
    {!stale && findings.length === 0 && <p className="helper">No findings reported. Review the draft before sending it.</p>}
    <ul className="criteria cv-findings">{findings.map(finding => {
      const dismissed = workspace!.dismissed.includes(finding.key);
      return <li key={finding.key} className="criterion">
        <span className="badge">{finding.priority}{dismissed ? ' · dismissed for this CV' : ''}</span>
        <blockquote>{finding.excerpt}</blockquote>{finding.relatedText && <blockquote>{finding.relatedText}</blockquote>}
        <p>{finding.reason}</p><p className="helper">{finding.action}</p>
        <div className="actions">
          {!dismissed && (finding.target === 'edit' ? <button type="button" onClick={() => onEdit(finding.excerpt)}>Edit this text</button>
            : <button type="button" disabled={blocked} onClick={() => finding.category === 'conflict' ? resolve(finding) : factInput.current?.focus()}>{finding.category === 'conflict' ? 'Resolve for this CV' : 'Add supporting fact'}</button>)}
          <button type="button" disabled={blocked} onClick={() => void perform({ action: 'dismiss', key: finding.key, dismissed: !dismissed })}>{dismissed ? 'Restore finding' : 'Dismiss for this CV'}</button>
        </div>
      </li>;
    })}</ul>
    {content && <section aria-label="Selected text rewrite"><h4>Rewrite selected text</h4>
      <p className="helper">Select text in the CV Markdown editor, then request a supported rewrite. An instruction does not confirm new facts.</p>
      {selection?.text && <blockquote>{selection.text}</blockquote>}
      <label>Rewrite instruction<input maxLength={4000} value={instruction} onChange={event => setInstruction(event.target.value)} /></label>
      <button type="button" disabled={blocked || !selection?.text || !instruction.trim()} onClick={() => void suggest()}>Suggest rewrite</button>
      {proposal && <div><h5>Proposed replacement</h5><pre className="cv-proposal">{proposal.text}</pre><div className="actions">
        <button type="button" disabled={blocked || proposal.original !== content || proposal.reportRunId !== reportRunId || proposal.facts !== JSON.stringify(workspace?.facts)} onClick={() => { onRewrite(proposal.selection, proposal.text); setProposal(null); }}>Accept rewrite</button>
        <button type="button" onClick={() => setProposal(null)}>Reject rewrite</button></div>{(proposal.original !== content || proposal.reportRunId !== reportRunId || proposal.facts !== JSON.stringify(workspace?.facts)) && <p className="helper">The draft or supporting evidence changed; request a new rewrite.</p>}</div>}
    </section>}
  </section>;
}
