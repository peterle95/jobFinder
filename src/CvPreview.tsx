import { createPortal } from 'react-dom';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import './CvPreview.css';

function CvPaper({ markdown }: { markdown: string }) {
  return <div className="cv-paper">
    <Markdown remarkPlugins={[remarkGfm]} skipHtml urlTransform={url => /^(https?:|mailto:|tel:)/i.test(url) ? url : ''} components={{
      a: ({ href, children }) => href ? <a href={href} target="_blank" rel="noreferrer">{children}</a> : <span>{children}</span>,
      // CV previews must not fetch images from generated or user-supplied URLs.
      img: ({ alt }) => <span>{alt}</span>,
    }}>{markdown}</Markdown>
  </div>;
}

export default function CvPreview({ markdown }: { markdown: string }) {
  return <>
    <section className="cv-preview" aria-label="CV page preview">
      <h4>PDF preview</h4>
      <p className="helper">A4 · black on white. The print dialog controls final pagination.</p>
      <CvPaper markdown={markdown} />
    </section>
    {createPortal(<div className="cv-print-sheet" aria-hidden="true"><CvPaper markdown={markdown} /></div>, document.body)}
  </>;
}
