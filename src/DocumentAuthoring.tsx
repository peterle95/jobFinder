import { useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import DocumentPreview from './DocumentPreview';

type DocumentKind = 'cv' | 'cover_letter';
/** The component that writes a CV or cover letter (ADR 0011). */
export type DocumentGenerator = 'algorithm' | 'opencode';
export const generatorLabels: Record<DocumentGenerator, string> = { algorithm: 'Built-in (on this device)', opencode: 'OpenCode' };
export const generatorPrivacy: Record<DocumentGenerator, string> = {
  algorithm: 'Documents are composed on this device from your Primary CV. No career text leaves the machine.',
  opencode: 'OpenCode writes freely worded documents using its own provider configuration; jobFinder does not observe where OpenCode sends career text.',
};
export type GeneratedDocument = { id: string; kind: DocumentKind; generatedContent: string; content: string; updatedAt: string; generationRunId?: string | null };
type DirectDocument = { kind: DocumentKind; content: string };
type AuthoringEvaluation = { id: string; posting: string; documents: GeneratedDocument[] };
type Origin = 'saved' | 'direct';
type Pending = { contextKey: string; version: number; action: 'generate' | 'save' };
type Options = {
  evaluation: AuthoringEvaluation | null;
  posting: string;
  paths?: string[];
  availability: { saved: string; direct: string; desktop: boolean };
  blocked: boolean;
  onDocumentsChange: (evaluationId: string, update: (documents: GeneratedDocument[]) => GeneratedDocument[]) => void;
  refreshActivity?: (evaluationId: string) => Promise<void>;
  refreshReadiness: () => Promise<unknown>;
};

const opencodeUnavailableNotice = 'OpenCode could not be reached. Check its readiness in Settings, then retry; existing documents and edits are preserved.';
const documentName = (kind: DocumentKind) => kind === 'cv' ? 'CV' : 'cover letter';

// App keeps selection, readiness and cross-workflow exclusion; this module keeps
// both authoring origins alive even when their workspace is not mounted.
export function useDocumentAuthoring({ evaluation, posting, paths, availability, blocked, onDocumentsChange, refreshActivity, refreshReadiness }: Options) {
  const [drafts, setDrafts] = useState<Record<Origin, Record<string, string>>>({ saved: {}, direct: {} });
  const [notices, setNotices] = useState<Record<string, string>>({});
  const noticeVersions = useRef<Record<string, number>>({});
  const [pending, setPending] = useState<Pending | null>(null);
  const activeRequest = useRef<Pending | null>(null);
  const [replacements, setReplacements] = useState<Record<string, DocumentKind[]>>({});
  const [directResults, setDirectResults] = useState<Record<string, DirectDocument[]>>({});
  const [printTarget, setPrintTarget] = useState<string | null>(null);
  const resetVersions = useRef({ saved: 0, direct: 0 });
  const origin: Origin = evaluation?.posting === posting ? 'saved' : 'direct';
  const contextKey = origin === 'saved' ? `saved:${evaluation!.id}` : `direct:${posting}`;
  const version = resetVersions.current[origin];
  const isResetVersionCurrent = () => resetVersions.current[origin] === version;
  const replaceKinds = replacements[contextKey] ?? [];
  const busy = pending !== null;
  const workBusy = blocked || busy;
  const gate = availability[origin];
  const documents: (DirectDocument | GeneratedDocument)[] = origin === 'saved' ? evaluation!.documents : directResults[contextKey] ?? [];
  const notice = notices[contextKey] ?? '';
  const keyFor = (document: DirectDocument | GeneratedDocument) => `${contextKey}:${origin === 'saved' && 'id' in document ? document.id : document.kind}`;
  const draftFor = (document: DirectDocument | GeneratedDocument) => drafts[origin][keyFor(document)] ?? document.content;
  const activePrintDocument = documents.find(document => keyFor(document) === printTarget) ?? documents.find(document => document.kind === 'cv') ?? documents[0];
  const setNotice = (notice: string) => {
    if (!isResetVersionCurrent()) return;
    noticeVersions.current[contextKey] = (noticeVersions.current[contextKey] ?? 0) + 1;
    setNotices(previous => isResetVersionCurrent() ? { ...previous, [contextKey]: notice } : previous);
  };
  const setReplaceKinds = (kinds: DocumentKind[]) => setReplacements(previous => ({ ...previous, [contextKey]: kinds }));

  function begin(action: Pending['action']) {
    if (activeRequest.current || blocked) return null;
    const request = { contextKey, version, action };
    activeRequest.current = request;
    setPending(request);
    return request;
  }

  function finish(request: Pending) {
    if (activeRequest.current !== request) return;
    activeRequest.current = null;
    setPending(null);
  }

  function reset(scope: 'saved' | 'all' = 'all') {
    resetVersions.current.saved++;
    if (scope === 'all') resetVersions.current.direct++;
    setDrafts(previous => ({ saved: {}, direct: scope === 'all' ? {} : previous.direct }));
    setNotices(previous => scope === 'all' ? {} : Object.fromEntries(Object.entries(previous).filter(([key]) => key.startsWith('direct:'))));
    setReplacements({});
    if (scope === 'all') setDirectResults({});
  }

  function readinessRestored() {
    setNotices(previous => Object.fromEntries(Object.entries(previous).filter(([, notice]) => notice !== opencodeUnavailableNotice)));
  }

  function clearUnchangedDrafts(documents: (DirectDocument | GeneratedDocument)[], startingDrafts: Record<string, string>) {
    setDrafts(previous => {
      const remaining = { ...previous[origin] };
      documents.forEach(document => {
        const key = keyFor(document);
        if (remaining[key] === startingDrafts[key]) delete remaining[key];
      });
      return { ...previous, [origin]: remaining };
    });
  }

  async function generate(kinds: DocumentKind[], replaceExisting = false) {
    if (workBusy || (origin === 'saved' ? !evaluation : !paths || !posting.trim())) return;
    const request = begin('generate');
    if (!request) return;
    const startingDrafts = drafts[origin];
    if (origin === 'saved') setReplaceKinds([]);
    setNotice(origin === 'direct' ? 'Tailoring documents from the posting and your career materials...'
      : replaceExisting ? 'Replacing generated content from frozen snapshots...' : 'Generating from frozen snapshots...');
    try {
      if (origin === 'saved') {
        const documents = await invoke<GeneratedDocument[]>('generate_documents', { request: { evaluationId: evaluation!.id, kinds, replaceExisting } });
        if (!isResetVersionCurrent()) return;
        onDocumentsChange(evaluation!.id, previous => [...previous.filter(document => !documents.some(saved => saved.kind === document.kind)), ...documents]);
        clearUnchangedDrafts(documents, startingDrafts);
        setReplaceKinds([]);
        setNotice('Generated Documents saved. Original generated versions are retained with each editable document.');
        // Refresh failure cannot turn a committed generation into a failed save.
        try { await refreshActivity?.(evaluation!.id); }
        catch { setNotice('Generated Documents saved. Activity could not be refreshed; reload local history to inspect the generation Run.'); }
      } else {
        const documents = await invoke<DirectDocument[]>('generate_documents_direct', { request: { posting, paths, kinds } });
        if (!isResetVersionCurrent()) return;
        setDirectResults(previous => ({ ...previous, [contextKey]: [...(previous[contextKey] ?? []).filter(document => !documents.some(result => result.kind === document.kind)), ...documents] }));
        clearUnchangedDrafts(documents, startingDrafts);
        setNotice('Tailored drafts ready. They are not saved; copy or print them now. Run an Evaluation to save versioned documents.');
      }
    } catch (error) {
      if (!isResetVersionCurrent()) return;
      const code = typeof error === 'object' && error !== null && 'code' in error ? error.code : undefined;
      let failureNotice: string;
      if (code === 'opencode_unavailable' || code === 'provider_error') {
        failureNotice = code === 'opencode_unavailable' ? opencodeUnavailableNotice
          : `The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry${origin === 'saved' ? '; existing documents and edits are preserved.' : '.'}`;
        void refreshReadiness().catch(() => {});
      } else if (code === 'cancelled') {
        failureNotice = origin === 'saved' ? 'Document generation cancelled. Existing content remains unchanged.' : 'Document tailoring cancelled. Existing drafts remain unchanged.';
      } else if (origin === 'saved' && code === 'document_exists' && !replaceExisting) {
        setReplaceKinds(kinds);
        failureNotice = 'Existing generated content is protected. Choose Replace only to explicitly replace saved edits.';
      } else if (origin === 'saved' && code === 'unavailable') {
        failureNotice = 'Generation acceptance or history could not be confirmed. Check storage and the working directory in Settings, then reload local history before retrying. Local drafts are preserved.';
      } else {
        const recovery = code === 'configuration' ? 'Open Settings and save valid settings before retrying.'
          : code === 'not_found' ? 'Reload local history and choose an accepted Evaluation, then retry.'
          : code === 'session_only' ? 'Connect Postgres and start a new Evaluation to save Generated Documents.'
          : code === 'conflict' ? 'Wait for active work to finish or reload an accepted Evaluation, then retry.'
          : code === 'unavailable' || code === 'missing' || code === 'migration' ? 'Check storage and the working directory in Settings, then retry.'
          : 'Check OpenCode readiness and the source boundary in Settings, then retry.';
        failureNotice = `${origin === 'saved' ? 'Generated Documents' : 'Tailored documents'} could not be ${code === 'invalid' ? 'validated' : 'generated'}. ${recovery} Existing content and drafts are preserved.`;
      }
      setNotice(failureNotice);
      if (origin === 'saved' && code !== 'document_exists') {
        const revision = noticeVersions.current[contextKey];
        try { await refreshActivity?.(evaluation!.id); }
        catch {
          if (noticeVersions.current[contextKey] === revision) {
            setNotice(`${failureNotice} Activity could not be refreshed; reload local history to check whether the attempt was recorded.`);
          }
        }
      }
    } finally { finish(request); }
  }

  async function cancel() {
    const request = activeRequest.current;
    if (!request || request.action !== 'generate' || request.contextKey !== contextKey || request.version !== version) return;
    setNotice(origin === 'saved' ? 'Cancelling document generation...' : 'Cancelling document tailoring...');
    try { await invoke('cancel_active_evaluation'); }
    catch { if (activeRequest.current === request) setNotice('Cancellation could not be requested. Wait for the current terminal outcome, then retry.'); }
  }

  async function save(document: GeneratedDocument) {
    if (!evaluation || origin !== 'saved') return;
    const request = begin('save');
    if (!request) return;
    const content = draftFor(document);
    const key = keyFor(document);
    try {
      const saved = await invoke<GeneratedDocument>('save_generated_document', { evaluationId: evaluation.id, documentId: document.id, content });
      if (!isResetVersionCurrent()) return;
      onDocumentsChange(evaluation.id, previous => previous.map(item => item.id === saved.id ? saved : item));
      setDrafts(previous => {
        if (previous.saved[key] !== content) return previous;
        const { [key]: _, ...remaining } = previous.saved;
        return { ...previous, saved: remaining };
      });
      setNotice(`${documentName(document.kind)} submitted edits saved. Any newer edits remain unsaved.`);
    } catch { setNotice(`${documentName(document.kind)} edits could not be saved. The local draft remains available.`); }
    finally { finish(request); }
  }

  async function copy(document: DirectDocument | GeneratedDocument) {
    const revision = (noticeVersions.current[contextKey] ?? 0) + 1;
    noticeVersions.current[contextKey] = revision;
    try {
      await navigator.clipboard.writeText(draftFor(document));
      if (noticeVersions.current[contextKey] === revision) setNotice(`${documentName(document.kind)} copied.`);
    } catch { if (noticeVersions.current[contextKey] === revision) setNotice(`${documentName(document.kind)} could not be copied. Select the text and copy it manually.`); }
  }

  function print(document: DirectDocument | GeneratedDocument) {
    const label = documentName(document.kind);
    try {
      // Commit the selected sheet before the native print dialog snapshots the DOM.
      flushSync(() => setPrintTarget(keyFor(document)));
      window.print();
      setNotice(`Choose Microsoft Print to PDF in the print dialog to save your ${label}. ${origin === 'saved'
        ? `Unsaved edits are included; use Save ${label} to keep them in jobFinder.` : 'These drafts are not saved in jobFinder; copy or print them now.'}`);
    } catch {
      setNotice(`The print dialog could not open. Your ${origin === 'direct' ? 'tailored ' : ''}${label} is still available; try Print / Save as PDF again.`);
    }
  }

  const gateId = origin === 'saved' ? 'document-gate' : 'direct-document-gate';
  const workspace = <section className={`generated-documents${origin === 'direct' ? ' direct-documents' : ''}`} aria-label={origin === 'saved' ? 'Generated documents' : 'Tailored documents'}>
    <h3>{origin === 'saved' ? 'Generated documents' : 'Tailor a CV / cover letter — no evaluation needed'}</h3>
    {origin === 'saved' && <p className="helper">OpenCode is required only for documents. Generate from this Evaluation’s accepted report and frozen snapshots. Documents stay editable here; generation never writes source material.</p>}
    {gate && <p className="helper" id={gateId}>{gate}.{origin === 'saved' ? ' The accepted report and Confirmations remain available.' : ''}</p>}
    <div className="actions" title={gate}>
      {([['cv'], ['cover_letter'], ['cv', 'cover_letter']] as DocumentKind[][]).map((kinds, index) => <button type="button" key={index}
        aria-describedby={index === 0 && gate ? gateId : undefined} title={gate} onClick={() => void generate(kinds)} disabled={!!gate || !availability.desktop || workBusy}>
        Generate {origin === 'direct' ? 'tailored ' : ''}{kinds.length === 2 ? 'both' : documentName(kinds[0])}
      </button>)}
      {pending?.contextKey === contextKey && pending.version === version && pending.action === 'generate' && <button type="button" onClick={() => void cancel()} disabled={!availability.desktop}>Cancel {origin === 'saved' ? 'generation' : 'tailoring'}</button>}
    </div>
    {origin === 'saved' && replaceKinds.length > 0 && <div className="document-replace"><p className="history-notice" role="status">{notice}</p>
      <button type="button" title={gate} onClick={() => void generate(replaceKinds, true)} disabled={!!gate || !availability.desktop || workBusy}>Replace {replaceKinds.length === 2 ? 'both' : documentName(replaceKinds[0])}</button></div>}
    {notice && (origin === 'direct' || replaceKinds.length === 0) && <p className="helper" role="status">{notice}</p>}
    {documents.map(document => {
      const draft = draftFor(document);
      const key = keyFor(document);
      const label = documentName(document.kind);
      return <section className="generated-document document-workspace" key={key}><div>
        {origin === 'saved' && 'id' in document && <p className="helper">{document.generationRunId ? `Generated by Run ${document.generationRunId}.` : 'Generation Run unavailable for this older document.'}</p>}
        <label>{label}<textarea aria-label={`${origin === 'direct' ? 'Tailored ' : ''}${label}`} value={draft}
          onChange={event => setDrafts(previous => ({ ...previous, [origin]: { ...previous[origin], [key]: event.target.value } }))} /></label>
        <div className="actions">
          {origin === 'saved' && 'id' in document && <button type="button" onClick={() => void save(document)} disabled={!availability.desktop || workBusy || !(key in drafts.saved)}>Save {label}</button>}
          <button type="button" onClick={() => void copy(document)}>Copy {label}</button>
          <button type="button" className="primary" onClick={() => print(document)} disabled={workBusy || !draft.trim()}>Print / Save as PDF</button>
        </div></div>
        <DocumentPreview markdown={draft} label={label} printable={document === activePrintDocument} />
      </section>;
    })}
  </section>;
  const savedCv = evaluation?.documents.find(document => document.kind === 'cv');
  return { busy, workspace, reset, readinessRestored, cvMarkdown: savedCv ? drafts.saved[`saved:${evaluation!.id}:${savedCv.id}`] ?? savedCv.content : undefined };
}
