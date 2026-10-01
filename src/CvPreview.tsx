import { createPortal } from 'react-dom';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import './CvPreview.css';

export function CvPaper({ markdown }: { markdown: string }) {
  return <div className="cv-paper">
    <Markdown remarkPlugins={[remarkGfm]} skipHtml urlTransform={url => /^(https?:|mailto:|tel:)/i.test(url) ? url : ''} components={{
      a: ({ href, children }) => href ? <a href={href} target="_blank" rel="noreferrer">{children}</a> : <span>{children}</span>,
      // CV previews must not fetch images from generated or user-supplied URLs.
      img: ({ alt }) => <span>{alt}</span>,
    }}>{markdown}</Markdown>
  </div>;
}

export function structureWarnings(markdown: string, kind: string): string[] {
  const warnings: string[] = [];
  const text = markdown.replace(/\\([\\`*_{}\[\]<>()#+\-.!|~>])/g, '$1');
  if (!markdown.trim()) warnings.push('The document is empty.');
  if (/\|.*\||<\/?(?:table|div|iframe)|!\[|```/i.test(markdown)) warnings.push('Tables, embedded content or code blocks can disrupt text extraction and reading order.');
  if (kind === 'cv' && !/^#{1,3}\s+(Professional Experience|Experience|Berufserfahrung|Education|Ausbildung|Projects|Projekte)\s*$/im.test(markdown)) warnings.push('A conventional experience, education or projects heading is missing.');
  if (kind === 'cv' && !/\b(?:19|20|21)\d{2}-(?:0[1-9]|1[0-2])\b/.test(text)) warnings.push('Check that entry dates use consistent YYYY-MM month/year formatting.');
  if (kind === 'cover_letter') {
    const paragraphs = text.trim().split(/\n\s*\n/).map(p => p.trim());
    const closing = paragraphs.findIndex(p => /^(thank you|vielen dank|kind regards|mit freundlichen grüßen|sincerely)/i.test(p));
    const bodies = paragraphs.slice(2, closing < 0 ? 2 : closing);
    if (bodies.length !== 2 || new Set(bodies.map(p => p.toLowerCase().replace(/[^\p{L}\p{N}]/gu, ''))).size !== 2) warnings.push('Check the opening, two distinct evidence paragraphs and closing.');
  }
  return warnings;
}

export default function CvPreview({ markdown, kind = 'cv', printable = true }: { markdown: string; kind?: 'cv' | 'cover_letter'; printable?: boolean }) {
  const warnings = structureWarnings(markdown, kind);
  return <>
    <section className="cv-preview" aria-label={kind === 'cv' ? 'CV page preview' : 'Cover letter page preview'}>
      <h4>PDF preview</h4>
      {warnings.length > 0 && <div role="status"><p>Structural checks — export remains available:</p><ul>{warnings.map(w => <li key={w}>{w}</li>)}</ul></div>}
      <CvPaper markdown={markdown} />
    </section>
    {printable && createPortal(<div className="cv-print-sheet" aria-hidden="true"><CvPaper markdown={markdown} /></div>, document.body)}
  </>;
}
