import { useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import './DocumentReview.css';

type Comment = { start: number; end: number; quote: string; note: string };
type Feedback = { id: string; corrected: string; summary: string; suggestions: string[]; status: string };
type Submission = { original: string; comments: Comment[]; draft: string };
export type Review = {
  original: string;
  comments: Comment[];
  result?: Feedback & { before: Submission; canUndo: boolean };
  error?: string;
};

// Textarea selections and the native feedback API both count UTF-16 offsets in the draft.
export const editorText = (text: string) => text.replace(/\r\n?/g, '\n');
const feedbackChanged = () => window.dispatchEvent(new Event('feedback-changed'));

export async function applyFeedback(request: Submission & { posting: string; evaluationId?: string; documentId?: string; paths?: string[] }, model?: string) {
  const result = await invoke<Feedback>('apply_document_feedback', { request, ...(model ? { model } : {}) });
  if (!result?.corrected?.trim() || !result.id?.trim() || !result.status?.trim() || typeof result.summary !== 'string'
    || !Array.isArray(result.suggestions) || !result.suggestions.every(item => typeof item === 'string')) {
    throw new Error('Invalid feedback response');
  }
  feedbackChanged();
  return { ...result, corrected: editorText(result.corrected) };
}

// Bound the changed span by the caret as well as the common prefix, so deleting
// the first of two identical words doesn't move its comment onto the second.
function moveComments(comments: Comment[], draft: string, next: string, caret: number) {
  if (!comments.length) return comments;
  const shift = next.length - draft.length;
  const limit = Math.min(caret, caret - shift);
  let left = 0;
  while (left < limit && draft[left] === next[left]) left++;
  let right = draft.length;
  while (right > left && right + shift > left && draft[right - 1] === next[right + shift - 1]) right--;
  return comments.map(comment => {
    if (comment.start === comment.end || comment.end <= left) return comment;
    const start = comment.start >= right ? comment.start + shift : Math.min(comment.start, left);
    const end = comment.end >= right ? comment.end + shift : right + shift;
    const quote = next.slice(start, end);
    // Keep an orphaned note visible for reattachment; never send a stale quote.
    return quote.trim() ? { ...comment, start, end, quote } : { ...comment, start, end: start };
  });
}

function highlights(draft: string, comments: Comment[]) {
  const parts: ReactNode[] = [];
  let cursor = 0;
  for (const { start, end } of [...comments].sort((a, b) => a.start - b.start)) {
    if (start === end || end <= cursor) continue;
    if (cursor < start) parts.push(draft.slice(cursor, start));
    parts.push(<mark key={end}>{draft.slice(Math.max(start, cursor), end)}</mark>);
    cursor = end;
  }
  parts.push(draft.slice(cursor));
  return parts;
}

type Props = {
  label: string;
  draft: string;
  review: Review;
  gate: string;
  busy: boolean;
  applying: boolean;
  modelPicker: ReactNode;
  onEdit: (review: Review, draft?: string) => void;
  onApply: () => void;
  children: ReactNode;
};

// The build can outlive the editor, including a switch to another application.
export function useGeneratorBuild(onStatus: (key: string, id: string, status: string) => void) {
  const [build, trackBuild] = useState<{ key: string; id: string } | null>(null);
  const [notice, setNotice] = useState('');
  const reportStatus = useEffectEvent(onStatus);
  useEffect(() => {
    if (!build) return;
    const { key, id } = build;
    let active = true;
    let timer: number;
    async function check() {
      let status;
      try {
        status = await invoke<string>('feedback_status', { id });
      } catch {
        status = 'Development status unavailable. Check Learning History.';
      }
      if (!active) return;
      if (status === 'pending') {
        timer = window.setTimeout(check, 2000);
        return;
      }
      reportStatus(key, id, status);
      setNotice(status);
      trackBuild(null);
      feedbackChanged();
    }
    timer = window.setTimeout(check, 2000);
    return () => { active = false; window.clearTimeout(timer); };
  }, [build]);
  const buildNotice = notice && <div className="build-notice">
    <p role="status">{notice}</p>
    <button type="button" onClick={() => setNotice('')}>Dismiss</button>
  </div>;
  return { trackBuild, buildNotice };
}

export default function DocumentReview({ label, draft, review, gate, busy, applying, modelPicker, onEdit, onApply, children }: Props) {
  const id = useId();
  const editor = useRef<HTMLTextAreaElement>(null);
  const backdrop = useRef<HTMLDivElement>(null);
  const lastNote = useRef<HTMLTextAreaElement>(null);
  const [selectionError, setSelectionError] = useState(false);
  const { comments, result, original } = review;

  function syncScroll() {
    if (backdrop.current && editor.current) backdrop.current.scrollTop = editor.current.scrollTop;
  }
  useLayoutEffect(syncScroll, [draft, comments]);

  function edit(next: Comment[], text?: string) {
    onEdit({ ...review, comments: next, error: undefined }, text);
  }

  function attach(index = comments.length) {
    const { selectionStart: start, selectionEnd: end } = editor.current!;
    const quote = draft.slice(start, end);
    if (!quote.trim()) {
      setSelectionError(true);
      editor.current!.focus();
      return;
    }
    setSelectionError(false);
    const next = [...comments];
    next[index] = { start, end, quote, note: comments[index]?.note ?? '' };
    flushSync(() => edit(next));
    if (index === comments.length) lastNote.current?.focus();
  }

  const detached = ({ start, end, quote }: Comment) => start === end || draft.slice(start, end) !== quote;
  const incomplete = comments.some(comment => !comment.note.trim() || detached(comment));
  const changed = draft !== original;
  return <>
    <div className="review-editor">
      <label htmlFor={id}>{label}</label>
      <div className="review-text">
        <div className="review-highlights" ref={backdrop} aria-hidden="true">{highlights(draft, comments)}</div>
        <textarea id={id} ref={editor} value={draft} aria-describedby={`${id}-help`} onScroll={syncScroll}
          onSelect={({ currentTarget }) => { if (currentTarget.selectionStart !== currentTarget.selectionEnd) setSelectionError(false); }}
          onChange={({ currentTarget: { value, selectionStart } }) => edit(moveComments(comments, draft, value, selectionStart), value)} />
      </div>
      <div className="actions">
        <button type="button" onClick={() => attach()} aria-describedby={`${id}-help`}>Add comment</button>
        {children}
      </div>
      {selectionError && <p className="field-error" role="alert">Select a passage in the cover letter first.</p>}
    </div>
    <aside className="review-sidebar" aria-labelledby={`${id}-heading`}>
      <h4 id={`${id}-heading`}>Document review</h4>
      <p className="helper" id={`${id}-help`}>Select a passage and choose Add comment, or edit and delete text directly. Comments stay out of copies and PDFs.</p>
      {comments.map((comment, index) => {
        const missing = detached(comment);
        const quoteId = `${id}-quote-${index}`;
        return <div key={index} className="review-comment">
          <blockquote id={quoteId}>{comment.quote}</blockquote>
          <label>Comment {index + 1}<textarea aria-describedby={quoteId} ref={index === comments.length - 1 ? lastNote : undefined}
            value={comment.note} onChange={({ target: { value } }) => edit(comments.map(item => item === comment ? { ...item, note: value } : item))} /></label>
          {missing && <p className="field-error">Passage no longer found. Select new text and reattach this comment, or remove it.</p>}
          <div className="actions">
            {missing ? <button type="button" onClick={() => attach(index)}>Reattach comment {index + 1}</button>
              : <button type="button" aria-describedby={quoteId} onClick={() => {
                editor.current!.focus();
                editor.current!.setSelectionRange(comment.start, comment.end);
              }}>Select passage {index + 1}</button>}
            <button type="button" onClick={() => edit(comments.filter(item => item !== comment))}>Remove comment {index + 1}</button>
          </div>
        </div>;
      })}
      {changed && <p className="helper">Your edits and deletions will be included.</p>}
      <p className="helper" id={`${id}-disclosure`}>Apply feedback sends the original letter, current draft, comments, job posting and supporting evidence to OpenCode, even for a built-in letter. OpenCode uses its configured provider.</p>
      {modelPicker}
      {gate && <p className="helper">{gate}</p>}
      <button type="button" className="primary" aria-describedby={`${id}-disclosure`} onClick={onApply}
        disabled={busy || !!gate || incomplete || !draft.trim() || (!changed && !comments.length)}>Apply feedback</button>
      {applying && <p role="status">Applying feedback with OpenCode…</p>}
      {review.error && <p className="field-error" role="alert">{review.error}</p>}
      {result && <div className="review-report">
        <h5>Feedback report</h5>
        <p role="status">{result.summary}</p>
        <p className="helper">{result.status === 'pending' ? 'Development work in progress…' : result.status}</p>
        {!!result.suggestions.length && <>
          <h5>Other suggestions (not applied)</h5>
          <ul>{result.suggestions.map((item, index) => <li key={index}>{item}</li>)}</ul>
        </>}
        <details>
          <summary>Compare before and after</summary>
          <h5>Before</h5><pre>{result.before.draft}</pre>
          <h5>After</h5><pre>{result.corrected}</pre>
        </details>
        {result.canUndo && <>
          <button type="button" disabled={busy || changed || !!comments.length} aria-describedby={`${id}-undo`}
            onClick={() => onEdit({ original: result.before.original, comments: result.before.comments, result: { ...result, canUndo: false } }, result.before.draft)}>
            Undo correction
          </button>
          <p className="helper" id={`${id}-undo`}>Undo restores the submitted draft and comments, not Learning History. It’s available until you make new edits.</p>
        </>}
      </div>}
    </aside>
  </>;
}
