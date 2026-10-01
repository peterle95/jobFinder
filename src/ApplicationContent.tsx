import { useEffect, useRef, useState, type FormEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';

type Variant = { text: string; approved: boolean };
type Fact = { id: string; kind: string; title: string; company: string; location: string; category: string; start: string | null; end: string | null; ongoing: boolean; tags: string[]; approved: boolean; conflict: boolean; partial: boolean; variants: Record<string, Variant> };
type Passage = { id: string; kind: string; factIds: string[]; tags: string[]; partial: boolean; variants: Record<string, Variant> };
type Library = { revision: number; content: { facts: Fact[]; passages: Passage[] } };
export type ContentSelection = { revision: number; reportRunId: string; language: string; ids: string[] | null; current: Record<string, boolean>; company: string; jobTitle: string; targetConfirmed: boolean };
type Preview = { candidates: { id: string; kind: string; text: string; score: number; eligible: boolean; reason: string }[]; documents: { kind: string; content: string; blockers: string[]; selectedIds: string[] }[]; warnings: string[]; current: [string, string][]; uncovered: string[] };
type Props = { evaluationId: string; reportRunId: string; sources: { sourcePath: string; content?: number[] }[]; disabled: boolean; generation: number; onChange: (selection: ContentSelection | null) => void };
const kinds = ['name', 'contact', 'experience', 'education', 'project', 'achievement', 'skill', 'language', 'location', 'availability', 'work_authorization'];
const blankFact = (): Fact => ({ id: crypto.randomUUID(), kind: 'experience', title: '', company: '', location: '', category: '', start: null, end: null, ongoing: false, tags: [], approved: false, conflict: false, partial: false, variants: { en: { text: '', approved: false }, de: { text: '', approved: false } } });
const blankPassage = (): Passage => ({ id: crypto.randomUUID(), kind: 'body', factIds: [], tags: [], partial: false, variants: { en: { text: '', approved: false }, de: { text: '', approved: false } } });

export default function ApplicationContent({ evaluationId, reportRunId, sources, disabled, generation, onChange }: Props) {
  const [library, setLibrary] = useState<Library | null>(null);
  const [selection, setSelection] = useState<ContentSelection>({ revision: 0, reportRunId, language: 'en', ids: null, current: {}, company: '', jobTitle: '', targetConfirmed: false });
  const [preview, setPreview] = useState<Preview | null>(null);
  const [notice, setNotice] = useState('Loading Application Content Library…');
  const [busy, setBusy] = useState(false);
  const [fact, setFact] = useState<Fact>(blankFact);
  const [passage, setPassage] = useState<Passage>(blankPassage);
  const [tab, setTab] = useState<'fact' | 'passage'>('fact');
  const [editing, setEditing] = useState(false);
  const mounted = useRef(true);
  const version = useRef(0);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; onChangeRef.current(null); }; }, []);

  async function update(request: object) {
    setBusy(true); onChangeRef.current(null); version.current++;
    try {
      const result = await invoke<Library>('application_content_library', { request });
      if (!mounted.current) return false;
      setLibrary(result);
      setSelection(s => ({ ...s, revision: result.revision, ids: null, current: {}, targetConfirmed: false }));
      setNotice('Saved. Changed wording and affected passages need explicit approval. Evaluation scores are unchanged.');
      return true;
    } catch {
      if (mounted.current) setNotice('Could not load or save the library. Check fields, dates and PostgreSQL; reload if another window changed it.');
      return false;
    } finally { if (mounted.current) setBusy(false); }
  }
  useEffect(() => { void update({ action: 'load' }); }, [evaluationId]);
  useEffect(() => {
    setSelection(s => ({ ...s, reportRunId, current: {}, targetConfirmed: false }));
  }, [reportRunId, generation]);
  useEffect(() => {
    onChangeRef.current(null); setPreview(null);
    const currentVersion = ++version.current;
    if (!library || busy || selection.reportRunId !== reportRunId) return;
    const timer = window.setTimeout(async () => {
      try {
        const result = await invoke<Preview>('preview_content_selection', { evaluationId, selection });
        if (!mounted.current || currentVersion !== version.current) return;
        setPreview(result);
        onChangeRef.current(result.current.every(([id]) => id in selection.current) ? selection : null);
      } catch {
        if (mounted.current && currentVersion === version.current) setNotice('Content Selection could not be checked. Reload the library and accepted report, then retry.');
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [library, selection, busy, evaluationId, reportRunId]);

  function choose(change: Partial<ContentSelection>) { onChangeRef.current(null); setSelection(s => ({ ...s, ...change })); }
  async function save(event: FormEvent) {
    event.preventDefault();
    if (!library) return;
    const content = tab === 'fact' ? { ...library.content, facts: [...library.content.facts.filter(f => f.id !== fact.id), fact] }
      : { ...library.content, passages: [...library.content.passages.filter(p => p.id !== passage.id), passage] };
    if (await update({ action: 'save', revision: library.revision, content })) { setFact(blankFact()); setPassage(blankPassage()); setEditing(false); }
  }
  async function remove(id: string) {
    if (!library) return;
    const content = { facts: library.content.facts.filter(f => f.id !== id), passages: library.content.passages.filter(p => p.id !== id && !p.factIds.includes(id)) };
    await update({ action: 'save', revision: library.revision, content });
  }
  const locked = busy || disabled || !library;
  const item = tab === 'fact' ? fact : passage;
  const dateEntry = tab === 'fact' && ['experience', 'education', 'project'].includes(fact.kind);
  const selectedIds = selection.ids ?? preview?.candidates.filter(c => c.eligible).map(c => c.id) ?? [];
  function move(id: string, delta: number) {
    const ids = [...selectedIds]; const index = ids.indexOf(id); const next = index + delta;
    if (index < 0 || next < 0 || next >= ids.length) return;
    [ids[index], ids[next]] = [ids[next], ids[index]]; choose({ ids });
  }
  return <section className="cv-tools" aria-label="Application Content Library" aria-busy={busy}>
    <h4>Application Content Library</h4>
    <p className="helper">Enter or paste facts and reusable wording, then explicitly approve their factual claims. Qualification verdicts do not approve employers, dates, examples or metrics. Edits to documents do not approve library content.</p>
    <div className="actions"><label>Document language<select value={selection.language} disabled={locked} onChange={e => choose({ language: e.target.value, ids: null, current: {}, targetConfirmed: false })}><option value="en">English</option><option value="de">Deutsch</option></select></label>
      <button type="button" disabled={busy || disabled} onClick={() => void update({ action: 'load' })}>Reload library</button></div>
    {notice && <p role="status">{notice}</p>}
    <div className="content-entry-grid"><details><summary>Read-only source text</summary>{sources.map(source => <section key={source.sourcePath}><h5>{source.sourcePath}</h5><pre className="cv-proposal">{source.content ? new TextDecoder().decode(new Uint8Array(source.content)) : 'Text unavailable. Open the original read-only Career Material to copy it.'}</pre></section>)}</details>
      <div><div className="actions"><button type="button" disabled={locked} aria-pressed={tab === 'fact'} onClick={() => { setTab('fact'); setEditing(false); setFact(blankFact()); }}>Career Fact</button><button type="button" disabled={locked} aria-pressed={tab === 'passage'} onClick={() => { setTab('passage'); setEditing(false); setPassage(blankPassage()); }}>Reusable passage</button></div>
        <form onSubmit={e => void save(e)}><fieldset disabled={locked}><legend>{editing ? 'Edit' : 'Add'} {tab === 'fact' ? 'Career Fact' : 'passage'}</legend>
          <label>Content type<select value={item.kind} onChange={e => tab === 'fact' ? setFact({ ...fact, kind: e.target.value, start: null, end: null, ongoing: false }) : setPassage({ ...passage, kind: e.target.value })}>{(tab === 'fact' ? kinds : ['summary', 'bullet', 'body']).map(kind => <option key={kind} value={kind}>{kind.replaceAll('_', ' ')}</option>)}</select></label>
          {tab === 'fact' && <><label>Fact label / job title<input required maxLength={500} value={fact.title} onChange={e => setFact({ ...fact, title: e.target.value })} /></label>
            {dateEntry && <><label>Company / institution<input required={fact.kind === 'experience'} maxLength={500} value={fact.company} onChange={e => setFact({ ...fact, company: e.target.value })} /></label><label>Role location<input required={fact.kind === 'experience'} maxLength={500} value={fact.location} onChange={e => setFact({ ...fact, location: e.target.value })} /></label>
              <div className="fields"><label>Start month<input type="month" required value={fact.start ?? ''} onChange={e => setFact({ ...fact, start: e.target.value })} /></label><label>End month<input type="month" required={!fact.ongoing} disabled={fact.ongoing} min={fact.start ?? undefined} value={fact.end ?? ''} onChange={e => setFact({ ...fact, end: e.target.value })} /></label></div>
              <label className="cv-check"><input type="checkbox" checked={fact.ongoing} onChange={e => setFact({ ...fact, ongoing: e.target.checked, end: null })} />Ongoing — reconfirm before each request</label></>}
            {fact.kind === 'skill' && <label>Skill category<select required value={fact.category} onChange={e => setFact({ ...fact, category: e.target.value })}><option value="">Choose category</option><option value="programming">Programming languages / Programmiersprachen</option><option value="frameworks">Frameworks</option><option value="tools">Tools / Werkzeuge</option><option value="methods">Methods / Methoden</option><option value="other">Other skills / Weitere Kenntnisse</option></select></label>}
            <label className="cv-check"><input type="checkbox" checked={fact.conflict} onChange={e => setFact({ ...fact, conflict: e.target.checked })} />Known unresolved conflict — block use</label>
            <label className="cv-check"><input type="checkbox" checked={fact.partial} onChange={e => setFact({ ...fact, partial: e.target.checked })} />Fact wording explicitly preserves partial qualification</label></>}
          {tab === 'passage' && <><fieldset><legend>Supporting Career Facts (required)</legend>{library?.content.facts.map(f => <label className="cv-check" key={f.id}><input type="checkbox" checked={passage.factIds.includes(f.id)} onChange={e => setPassage({ ...passage, factIds: e.target.checked ? [...passage.factIds, f.id] : passage.factIds.filter(id => id !== f.id) })} />{f.title}</label>)}</fieldset>
            <label className="cv-check"><input type="checkbox" checked={passage.partial} onChange={e => setPassage({ ...passage, partial: e.target.checked })} />Wording explicitly preserves partial qualification</label></>}
          {['en', 'de'].map(language => <label key={language}>{language === 'en' ? 'English' : 'German'} wording{dateEntry ? ' (job title / entry title)' : ''}<textarea maxLength={8000} value={item.variants[language]?.text ?? ''} onChange={e => {
            const variants = { ...item.variants, [language]: { text: e.target.value, approved: false } };
            if (tab === 'fact') setFact({ ...fact, variants }); else setPassage({ ...passage, variants });
          }} /></label>)}
          <label>Matching tags (comma-separated)<input maxLength={3000} value={item.tags.join(',')} onChange={e => { const tags = e.target.value.split(','); if (tab === 'fact') setFact({ ...fact, tags }); else setPassage({ ...passage, tags }); }} onBlur={() => { const tags = item.tags.map(t => t.trim()).filter(Boolean); if (tab === 'fact') setFact({ ...fact, tags }); else setPassage({ ...passage, tags }); }} /></label>
          <button type="submit" disabled={tab === 'passage' && passage.factIds.length === 0}>Save unapproved changes</button>
        </fieldset></form></div></div>
    <ul className="source-list">{library && [...library.content.facts, ...library.content.passages].map(entry => {
      const isFact = 'approved' in entry;
      const variant = entry.variants[selection.language];
      const approved = !!variant?.approved && (!isFact || entry.approved);
      return <li key={entry.id}><strong>{entry.kind}: {isFact ? entry.title : ''}</strong><p>{variant?.text || `Missing ${selection.language} translation — add wording manually.`}</p>
        <span className="badge">{approved ? 'Approved wording and claims' : 'Needs approval'}</span>
        <div className="actions"><button type="button" disabled={locked || !variant?.text.trim() || (isFact && entry.conflict)} onClick={() => void update({ action: 'approve', revision: library.revision, id: entry.id, language: selection.language, approved: !approved })}>{approved ? 'Withdraw approval' : 'Approve wording, tags and factual claims'}</button>
          <button type="button" disabled={locked} onClick={() => { setEditing(true); if (isFact) { setTab('fact'); setFact(entry); } else { setTab('passage'); setPassage(entry); } }}>Edit content</button>
          <button type="button" disabled={locked} onClick={() => void remove(entry.id)}>Remove{isFact ? ' fact and dependent passages' : ' passage'}</button></div></li>;
    })}</ul>
    <fieldset disabled={locked}><legend>Confirm current information for this generation request</legend>
      <p className="helper">Shared by both documents. Stable approvals persist; ongoing employment, location, availability and work authorization must be confirmed or omitted each time.</p>
      {library?.content.facts.filter(f => f.approved && (f.ongoing || ['location', 'availability', 'work_authorization'].includes(f.kind))).map(f => <label key={f.id}>{f.title}<select value={f.id in selection.current ? String(selection.current[f.id]) : ''} onChange={e => { const current = { ...selection.current }; if (e.target.value) current[f.id] = e.target.value === 'true'; else delete current[f.id]; choose({ current }); }}><option value="">Choose confirm or omit</option><option value="true">Confirm still accurate</option><option value="false">Omit this information</option></select></label>)}
      <label>Confirmed company<input maxLength={500} value={selection.company} onChange={e => choose({ company: e.target.value, targetConfirmed: false })} /></label>
      <label>Confirmed job title<input maxLength={500} value={selection.jobTitle} onChange={e => choose({ jobTitle: e.target.value, targetConfirmed: false })} /></label>
      <label className="cv-check"><input type="checkbox" checked={selection.targetConfirmed} disabled={!selection.company.trim() || !selection.jobTitle.trim()} onChange={e => choose({ targetConfirmed: e.target.checked })} />Company and job title are correct for this request</label>
    </fieldset>
    <h4>Content Selection</h4><p className="helper">Matching ranks approved tags only. All eligible Professional Experience roles remain in reverse chronology; up to four relevant bullets per role. Missing translations and unsupported requirements are never generated.</p>
    <button type="button" disabled={locked} onClick={() => choose({ ids: null })}>Reset to relevance ordering</button>
    {preview && <><ul className="source-list">{preview.candidates.map(c => <li key={c.id}><label className="cv-check"><input type="checkbox" disabled={locked || !c.eligible || c.kind === 'experience'} checked={c.eligible && (c.kind === 'experience' || selectedIds.includes(c.id))} onChange={e => choose({ ids: e.target.checked ? [...selectedIds, c.id] : selectedIds.filter(id => id !== c.id) })} />{c.kind}: {c.text || c.id} — relevance {c.score}</label>{c.reason && <p className="helper">{c.reason}</p>}
      {c.eligible && c.kind !== 'experience' && <div className="actions"><button type="button" disabled={locked || selectedIds.indexOf(c.id) <= 0} onClick={() => move(c.id, -1)}>Move up</button><button type="button" disabled={locked || !selectedIds.includes(c.id) || selectedIds.at(-1) === c.id} onClick={() => move(c.id, 1)}>Move down</button></div>}</li>)}</ul>
      {preview.documents.map(d => <details key={d.kind}><summary>{d.kind === 'cv' ? 'CV' : 'Cover letter'} structure preview{d.blockers.length ? ' — blocked' : ' — ready'}</summary>{d.blockers.map(b => <p role="status" key={b}>{b}</p>)}<pre className="cv-proposal">{d.content}</pre></details>)}
      {!!preview.warnings.length && <div><h5>Date checks</h5><ul>{preview.warnings.map(w => <li key={w}>{w}</li>)}</ul></div>}
      {!!preview.uncovered.length && <div><h5>Uncovered requirements</h5><ul>{preview.uncovered.map((u, i) => <li key={i}>{u}</li>)}</ul></div>}</>}
  </section>;
}
