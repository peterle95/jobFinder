// THROWAWAY prototype for issue #34: three export-action locations on the existing Evaluation page, switchable via ?variant=.
import { useEffect, useState, type ReactNode } from 'react';
import './PrototypeGeneratedCv.css';

const SAMPLE = `# Alex Example
alex.example@example.com · Berlin, Germany · alex.example.dev

## Profile
Fictional product engineer. Replace this sample with verified experience before applying.

## Experience
### Product engineer · Example Studio · 2022–present
- Built accessible interfaces for a fictional job-search product.
- Worked with designers to simplify forms and document review.

### Frontend engineer · Sample Works · 2019–2022
- Improved loading performance across an internal dashboard.
- Documented reusable components for a small team.

## Skills
- React, TypeScript, HTML and CSS
- Product collaboration and accessibility

## Education
Example degree · Fictional University · 2019`;

const VARIANTS = {
  A: 'Editor + page',
  B: 'Preview step',
  C: 'Print-first desk',
} as const;
type Variant = keyof typeof VARIANTS;
const choices = Object.keys(VARIANTS) as Variant[];

// Tiny CV sample renderer: headings, plain paragraphs, and bullet lists; text is always escaped by React.
function cvBlocks(markdown: string): ReactNode[] {
  const blocks: ReactNode[] = [];
  let paragraph: string[] = [];
  let bullets: string[] = [];
  const flush = () => {
    if (paragraph.length) blocks.push(<p key={blocks.length}>{paragraph.join(' ')}</p>);
    if (bullets.length) blocks.push(<ul key={blocks.length}>{bullets.map((text, index) => <li key={index}>{text}</li>)}</ul>);
    paragraph = [];
    bullets = [];
  };
  for (const line of markdown.replace(/\r\n/g, '\n').split('\n')) {
    const heading = /^(#{1,3})\s+(.+)$/.exec(line);
    const bullet = /^\s*[-*]\s+(.+)$/.exec(line);
    if (heading) {
      flush();
      const title = heading[2];
      blocks.push(heading[1].length === 1 ? <h1 key={blocks.length}>{title}</h1>
        : heading[1].length === 2 ? <h2 key={blocks.length}>{title}</h2> : <h3 key={blocks.length}>{title}</h3>);
    } else if (bullet) {
      if (paragraph.length) flush();
      bullets.push(bullet[1]);
    } else if (!line.trim()) {
      flush();
    } else {
      if (bullets.length) flush();
      paragraph.push(line.trim());
    }
  }
  flush();
  return blocks;
}

function Paper({ markdown, className = '' }: { markdown: string; className?: string }) {
  return <article className={`prototype-pdf-paper ${className}`} aria-label="CV page preview">{cvBlocks(markdown)}</article>;
}

function PrototypeSwitcher({ current, onChange }: { current: Variant; onChange: (variant: Variant) => void }) {
  const shift = (step: number) => onChange(choices[(choices.indexOf(current) + step + choices.length) % choices.length]);
  return <nav className="prototype-pdf-switcher" aria-label="Prototype layouts">
    <button type="button" onClick={() => shift(-1)} aria-label="Previous layout">←</button>
    <span>{current} — {VARIANTS[current]}</span>
    <button type="button" onClick={() => shift(1)} aria-label="Next layout">→</button>
  </nav>;
}

export default function PrototypeGeneratedCv({ sourceMarkdown }: { sourceMarkdown?: string }) {
  const [markdown, setMarkdown] = useState(sourceMarkdown ?? SAMPLE);
  const [variant, setVariant] = useState<Variant>(() => {
    const requested = new URLSearchParams(window.location.search).get('variant');
    return requested && requested in VARIANTS ? requested as Variant : 'A';
  });
  const [previewOpen, setPreviewOpen] = useState(false);

  useEffect(() => { setMarkdown(sourceMarkdown ?? SAMPLE); }, [sourceMarkdown]);

  function selectVariant(next: Variant) {
    const url = new URL(window.location.href);
    url.searchParams.set('variant', next);
    window.history.replaceState(null, '', url);
    setVariant(next);
    setPreviewOpen(false);
  }

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!['ArrowLeft', 'ArrowRight'].includes(event.key) || event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.target instanceof HTMLElement && event.target.closest('input, textarea, select, [contenteditable]')) return;
      selectVariant(choices[(choices.indexOf(variant) + (event.key === 'ArrowRight' ? 1 : choices.length - 1)) % choices.length]);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [variant]);

  const editor = <label>CV · editable Markdown
    <textarea value={markdown} onChange={event => setMarkdown(event.target.value)} spellCheck={false} aria-label="CV Markdown for PDF sample" />
  </label>;
  const print = <button type="button" className="primary" onClick={() => window.print()}>Print / Save as PDF</button>;

  return <section className="prototype-pdf" aria-label="Throwaway CV PDF prototype">
    <div className="prototype-pdf-intro">
      <p className="eyebrow">Throwaway prototype · issue #34</p>
      <h3>Where should CV → PDF live?</h3>
      <p>Compare three action placements in the existing Generated Documents area. Edit the Markdown, then try the print dialog and choose <strong>Microsoft Print to PDF</strong> on Windows. No server or file is written by this page.</p>
      <p className="helper">Proposed v1: A — put Print / Save as PDF next to Save CV and Copy CV. Use WebView print + plain A4 styling, black text, no template picker. CV only; cover-letter PDF is out. This sample renders headings, paragraphs and bullets; richer Markdown needs a proper renderer in implementation.</p>
    </div>
    <div className="prototype-pdf-context">
      <p className="eyebrow">{sourceMarkdown === undefined ? 'Fictional sample Evaluation' : 'Selected Evaluation'}</p>
      <p><strong>Generated documents</strong> · CV {sourceMarkdown === undefined ? 'sample' : 'from this Evaluation'} · cover letter stays Markdown</p>
      <p className="helper" role="status">{variant} — {VARIANTS[variant]} · {markdown.length} characters · edits are local to this prototype; reloading restores {sourceMarkdown === undefined ? 'the sample' : 'the selected CV'}.</p>
    </div>

    {variant === 'A' && <div className="prototype-pdf-split">
      <div><h3>Generated CV</h3>{editor}<div className="actions"><button type="button" disabled>Save CV</button><button type="button" disabled>Copy CV</button>{print}<span className="helper">Action sits beside the Markdown editor.</span></div></div>
      <div><h3>PDF preview</h3><Paper markdown={markdown} /></div>
    </div>}

    {variant === 'B' && <div className="prototype-pdf-step">
      {!previewOpen ? <><h3>Generated CV</h3>{editor}<div className="actions"><button type="button" disabled>Save CV</button><button type="button" disabled>Copy CV</button><button type="button" className="primary" onClick={() => setPreviewOpen(true)}>Review PDF layout</button><span className="helper">Review before opening the native print dialog.</span></div></>
        : <><div className="prototype-pdf-toolbar"><div><h3>Review CV for PDF</h3><p className="helper">Page view is a guide; the native print dialog controls the final PDF.</p></div><div className="actions"><button type="button" onClick={() => setPreviewOpen(false)}>Back to Markdown</button>{print}</div></div><Paper markdown={markdown} /></>}
    </div>}

    {variant === 'C' && <div className="prototype-pdf-first">
      <div className="prototype-pdf-toolbar"><div><h3>Generated CV · print copy</h3><p className="helper">The export action leads; Markdown editing is secondary.</p></div>{print}</div>
      <Paper markdown={markdown} />
      <details><summary>Edit CV Markdown</summary>{editor}</details>
    </div>}

    <div className="prototype-pdf-sheet" aria-hidden="true"><Paper markdown={markdown} /></div>
    <PrototypeSwitcher current={variant} onChange={selectVariant} />
  </section>;
}
