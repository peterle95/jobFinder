import { createPortal } from 'react-dom';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import './DocumentPreview.css';

function DocumentPaper({ markdown }: { markdown: string }) {
  return <div className="document-paper">
    <Markdown remarkPlugins={[remarkGfm]} skipHtml urlTransform={url => /^(https?:|mailto:|tel:)/i.test(url) ? url : ''} components={{
      a: ({ href, children }) => href ? <a href={href} target="_blank" rel="noreferrer">{children}</a> : <span>{children}</span>,
      // Document previews must not fetch images from generated or user-supplied URLs.
      img: ({ alt }) => <span>{alt}</span>,
    }}>{markdown}</Markdown>
  </div>;
}

export default function DocumentPreview({ markdown, label, printable }: { markdown: string; label: string; printable: boolean }) {
  return <>
    <section className="document-preview" aria-label={`${label} page preview`}>
      <h4>PDF preview</h4>
      <DocumentPaper markdown={markdown} />
    </section>
    {printable && createPortal(<div className="document-print-sheet" aria-hidden="true"><DocumentPaper markdown={markdown} /></div>, document.body)}
  </>;
}
