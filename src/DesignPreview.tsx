// Development-only fixture: the production views above the real desktop bridge.
import { useEffect, useRef, useState } from 'react';
import { DesignIndex, DesignShell, ReportView, StartView, type DesignScreen } from './EvaluationViews';
import type { Criterion, Report, Run } from './App';

const titles = [
  'Professional experience in UI/UX design, product design, or game UI/UX design, ideally for mobile apps or games.',
  'A strong understanding of UX principles, information architecture, interaction patterns, and responsive/adaptive interface design.',
  'The ability to turn requirements and complex interactions into simple and understandable user experiences.',
  'The ability to explain and communicate your design decisions clearly.',
  'A collaborative mindset and experience working closely with developers and other product disciplines.',
  'Professional experience in the games or mobile games industry.',
  'Experience designing UI/UX for games with complex rules or game mechanics.',
  'Experience with multiplayer or social gaming experiences.',
  'Experience with usability testing and user research.',
  'Experience using analytics and player behavior data to inform design decisions.',
  'Experience designing and maintaining larger design systems.',
  'Knowledge of accessibility and inclusive design principles.',
];
const supporting = ['du verbindest kreatives design mit technischem know how und hast ein gespür für marken digitale produkte und user experience', 'knowledge of web design and ux5', 'strong frontend engineering and thoughtful interaction design', 'ux ui design experience'];
const criteria: Criterion[] = titles.map((title, index) => ({ title, weight: index < 5 ? 13 : 5, status: [3, 4, 11].includes(index) ? 'meets' : index < 3 ? 'partially_meets' : 'unknown', rationale: '', evidence: [],
  ...(index === 0 ? { qualification: { verdict: 'partially_have' as const, source: 'remembered' as const, supportingQualifications: supporting.map(statement => ({ statement, verdict: 'have' as const })) } } : {}),
}));
const report: Report = { score: 56, recommendation: 'Partial match', criteria, strengths: [titles[3], titles[4], titles[11]], uncertainty: titles.filter((_, index) => ![3, 4, 11].includes(index)), gaps: [], conflicts: [], actions: [], sources: [] };
const run: Run = { id: '181', model: 'jev-1.13.0', effort: 'structured-decision', lifecycle: 'completed', priorRunId: null, promptVersion: '', contractVersion: '' };
const labels = ['I have this', 'I partially have this', 'I don’t have this'];
const readScreen = (): DesignScreen => {
  const value = new URLSearchParams(window.location.search).get('design');
  return ['start', 'review', 'breakdown', 'evidence'].includes(value ?? '') ? value as DesignScreen : 'index';
};

export default function DesignPreview() {
  const [screen, setScreen] = useState(readScreen);
  const [posting, setPosting] = useState('');
  const [answers, setAnswers] = useState<Record<string, number>>(() => {
    try {
      const saved = JSON.parse(localStorage.getItem('jobfinder-design-review') ?? '{}');
      return saved && typeof saved === 'object' && !Array.isArray(saved) ? saved : {};
    } catch { return {}; }
  });
  const [notice, setNotice] = useState('');
  const [opaque, setOpaque] = useState(false);
  const settings = useRef<HTMLDialogElement>(null);
  const history = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const pop = () => setScreen(readScreen());
    window.addEventListener('popstate', pop);
    return () => window.removeEventListener('popstate', pop);
  }, []);
  function navigate(next: DesignScreen) {
    const url = new URL(window.location.href);
    url.searchParams.set('design', next);
    window.history.pushState(null, '', url);
    setScreen(next);
    setNotice('');
    window.scrollTo(0, 0);
  }
  const controls = (title: string, heading: string) => <div className="choices" role="group" aria-label={`${heading}: ${title}`}>{labels.map((label, index) => <button type="button" key={label} aria-pressed={answers[title] === index} onClick={() => {
    const updated = { ...answers, [title]: index };
    setAnswers(updated);
    try { localStorage.setItem('jobfinder-design-review', JSON.stringify(updated)); setNotice(`Saved locally · ${label}. Example score unchanged.`); }
    catch { setNotice(`Selected for this visit · Storage unavailable. Example score unchanged.`); }
  }}>{label}</button>)}</div>;
  return <div className={opaque ? 'design-opaque' : undefined}>
    <DesignShell screen={screen} onNavigate={navigate} sample onSettings={() => settings.current?.showModal()} onHistory={() => history.current?.showModal()}>
      {screen === 'index' ? <DesignIndex onNavigate={navigate} /> : screen === 'start' ? <StartView posting={posting} onPosting={setPosting} onSubmit={() => navigate('review')} canStart={!!posting.trim()} /> :
        <ReportView screen={screen} report={screen === 'breakdown' ? { ...report, criteria: criteria.slice(0, 6) } : report} run={run} lifecycle="accepted" selectedCriterion={0} onCriterion={() => navigate('evidence')} onNavigate={navigate} renderControls={controls} renderEvidence={() => null} reviewed={report.uncertainty.filter(title => [0, 1, 2].includes(answers[title])).length} sample onQualification={() => {}} />}
      <span className="design-announcement" role="status">{notice}</span>
    </DesignShell>
    <dialog className="design-dialog" ref={settings}><h2>Display settings</h2><label><input type="checkbox" checked={opaque} onChange={event => setOpaque(event.target.checked)} /> Reduce transparency</label><p>Use opaque surfaces for a quieter, higher-contrast workspace.</p><form method="dialog"><button>Done</button></form></dialog>
    <dialog className="design-dialog" ref={history}><h2>Local history</h2><p>Supplied example · Run 181</p><button onClick={() => { history.current?.close(); navigate('review'); }}>56 / 100 · Partial match</button><p>This preview contains the result from your screenshots.</p><form method="dialog"><button>Close</button></form></dialog>
  </div>;
}
