// THROWAWAY prototype for issue #36: WINNER = variant B (stepped wizard). Losers A/C dropped per reviewer pick.
// Run: npm run dev:web, open http://127.0.0.1:1420/?prototype=tutorial. DEV-only, in-memory stubs, no mutations.
// Assumptions (issues #34/#35 still open): PDF = WebView print-to-PDF, CV-only, plain v1 styling, action beside editor (variant A of #34).
// Degraded mode = Jev mandatory fail-closed; Postgres optional with local fallback + banner; OpenCode optional, docs-only prompt.
import { useState } from 'react';
import './PrototypeGeneratedCv.css';

// Proposed README quickstart outline (docs half of #36) — rendered read-only inside the prototype so docs + guide are judged together.
const QUICKSTART = `1. Install jobFinder for your Windows user (signed setup.exe; WebView2 bootstrapped if missing).
2. First launch: enter Jev API key → Save & check setup (key goes to OS credential store, never config.json).
3. Point source boundary at any folder + list CV files (no Obsidian assumed; one absolute file per line).
4. Optional: skip PostgreSQL (local fallback keeps history on this device) or Create local database; skip OpenCode (Evaluation works, documents disabled with prompt).
5. Paste a posting → Start Evaluation → read score/criteria (unknown ≠ miss) → confirm items → Generate CV → Print / Save as PDF.`;

const STEPS = [
  { id: 'key', title: 'Add your Jev key', body: 'Required. Saved in the OS credential store. Without it Evaluation cannot run.', cta: 'Go to Settings → Jev API key' },
  { id: 'sources', title: 'Point at your career files', body: 'Any folder + your CV files, one per line. No Obsidian vault needed.', cta: 'Go to Settings → Career-material files' },
  { id: 'optional', title: 'PostgreSQL + OpenCode (optional)', body: 'Skip both and still evaluate. Postgres fallback keeps history locally; without OpenCode the Generate buttons show a guide-only prompt.', cta: 'Dismiss, connect later from banner' },
  { id: 'evaluate', title: 'Run your first Evaluation', body: 'Paste one posting, Start Evaluation, read the 0–100 report. Unknown means “no evidence”, not a fail.', cta: 'Paste posting below' },
  { id: 'pdf', title: 'Export the CV to PDF', body: 'Generate CV (needs OpenCode), then Print / Save as PDF → Microsoft Print to PDF. Cover-letter PDF is out of v1.', cta: 'Try Generate CV' },
] as const;

export default function PrototypeTutorial() {
  const [done, setDone] = useState<Set<string>>(new Set(['key']));
  const [step, setStep] = useState(0);
  const toggle = (id: string) => setDone(p => { const n = new Set(p); if (n.has(id)) n.delete(id); else n.add(id); return n; });

  return <section className="prototype-pdf" aria-label="Throwaway first-run tutorial prototype">
    <div className="prototype-pdf-intro">
      <p className="eyebrow">Throwaway prototype · issue #36 · winner: B stepped wizard (blocked by #34 PDF + #35 degraded-mode — assumptions below, not decisions)</p>
      <h3>First run for a Windows job-seeker with nothing installed?</h3>
      <p>One step at a time with Back / Done-next / Skip. All state is in-memory stubs; buttons navigate nowhere.</p>
      <details><summary>Proposed README quickstart outline (5 lines)</summary><pre style={{ whiteSpace: 'pre-wrap', fontSize: 13 }}>{QUICKSTART}</pre></details>
    </div>
    <div className="prototype-pdf-context">
      <p><strong>Stub first-run status</strong> · Jev key missing → Settings prompt · Postgres skipped → “local history on this device” banner · OpenCode absent → Generate shows guide-only prompt</p>
      <p className="helper" role="status">Prototype state: {done.size}/{STEPS.length} steps ticked · edits clear on reload.</p>
    </div>

    <div className="prototype-pdf-step">
      <h3>Step {step + 1} of {STEPS.length}: {STEPS[step].title}</h3>
      <p>{STEPS[step].body}</p>
      <p className="helper">{STEPS[step].cta} (stub — no navigation)</p>
      <div className="actions">
        <button type="button" disabled={step === 0} onClick={() => setStep(step - 1)}>Back</button>
        <button type="button" className="primary" onClick={() => { toggle(STEPS[step].id); if (step < STEPS.length - 1) setStep(step + 1); }}>
          {step === STEPS.length - 1 ? 'Finish walkthrough' : 'Done — next step'}</button>
        <button type="button" onClick={() => { if (step < STEPS.length - 1) setStep(step + 1); }}>Skip for now</button>
      </div>
      <p className="helper">Progress: {done.size}/{STEPS.length} ticked · dots: {STEPS.map((s, i) => (i === step ? '●' : done.has(s.id) ? '◕' : '○')).join(' ')}</p>
    </div>
  </section>;
}
