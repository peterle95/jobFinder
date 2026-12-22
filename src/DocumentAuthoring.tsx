import { useEffect, useEffectEvent, useId, useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import DocumentPreview from './DocumentPreview';
import DocumentExplanation, { decodeExplanation } from './DocumentExplanation';
import DocumentReview, { applyFeedback, editorText, useGeneratorBuild, type Review } from './DocumentReview';
import { useOpenCodeModels } from './OpenCodeModels';
import './SplitDocuments.css';

type DocumentKind = 'cv' | 'cover_letter';
type DocumentLanguage = 'english' | 'german';
type LanguageOptions = { detected: DocumentLanguage | null; selected: DocumentLanguage; english: string | null; german: string | null };
/** The component that writes a CV or cover letter (ADR 0011). */
export type DocumentGenerator = 'algorithm' | 'opencode';
export const generatorLabels: Record<DocumentGenerator, string> = { algorithm: 'Built-in (on this device)', opencode: 'OpenCode' };
export const generatorPrivacy: Record<DocumentGenerator, string> = {
  algorithm: 'Documents are composed on this device from your Primary CV. Generation is local. Apply feedback sends the letter and supporting evidence to OpenCode.',
  opencode: 'OpenCode writes freely worded documents using its own provider configuration; jobFinder does not observe where OpenCode sends career text.',
};
export type GeneratedDocument = { id: string; kind: DocumentKind; generatedContent: string; content: string; updatedAt: string; generationRunId?: string | null };
type DirectDocument = { kind: DocumentKind; content: string };
// A direct draft keeps the explanation of the generation that produced it.
type DirectResult = DirectDocument & { explanation?: unknown };
type AuthoringRun = { id: string; provider?: string; diagnostics?: { kind: string; content: number[] }[] };
type AuthoringEvaluation = { id: string; posting: string; documents: GeneratedDocument[]; runs?: AuthoringRun[] };
type Origin = 'saved' | 'direct';
type Pending = { contextKey: string; version: number; action: 'generate' | 'save' | 'website' | 'feedback' };
type Options = {
  evaluation: AuthoringEvaluation | null;
  posting: string;
  paths?: string[];
  /** Gates that apply to every generator; OpenCode readiness is applied here only when OpenCode is chosen. */
  availability: { saved: string; direct: string; desktop: boolean; opencodeReady: boolean };
  defaultGenerator: DocumentGenerator;
  blocked: boolean;
  split?: boolean;
  onDocumentsChange: (evaluationId: string, update: (documents: GeneratedDocument[]) => GeneratedDocument[]) => void;
  refreshActivity?: (evaluationId: string) => Promise<void>;
  refreshReadiness: () => Promise<unknown>;
};

const opencodeUnavailableNotice = 'OpenCode could not be reached. Check its readiness in Settings, then retry; existing documents and edits are preserved.';
// Fixed native messages of the built-in generator (documents.rs); shown as they are.
const builtInErrors = ['primary_cv_missing', 'primary_cv_unsupported', 'primary_cv_encoding', 'primary_cv_not_english', 'primary_cv_not_in_evaluation', 'primary_cv_language_mismatch', 'primary_cv_unavailable', 'no_requirements', 'no_supported_requirements', 'invalid_report'];
const documentName = (kind: DocumentKind) => kind === 'cv' ? 'CV' : 'cover letter';
const documentOutputs = {
  both: { label: 'CV + cover letter', kinds: ['cv', 'cover_letter'] },
  cv: { label: 'CV', kinds: ['cv'] },
  cover_letter: { label: 'Cover letter', kinds: ['cover_letter'] },
} satisfies Record<string, { label: string; kinds: DocumentKind[] }>;
type DocumentOutput = keyof typeof documentOutputs;

// Company details the user confirms for one cover letter (ADR 0011). They live
// only in this hook and in the generation request; native validation is authoritative.
type CompanyField = 'name' | 'role' | 'focus';
type CompanySuggestion = Record<CompanyField, string> & { sourceText: string; germanSection: boolean; germanExcerpt: string; websiteCandidates: string[] };
// What one website lookup returned; it is used once, for this authoring context only.
type WebsiteResult = { focus: string; sourceText: string; sourceUrl: string; host: string };
type CompanyDetails = { values: Record<CompanyField, string>; edited: CompanyField[]; suggestion?: CompanySuggestion; confirmedExcerpt?: string; website: string; websiteResult?: WebsiteResult; websiteMessage?: string };
type CompanyPayload = { name?: string; role?: string; focus?: string; source?: 'posting' | 'posting_german_excerpt' | 'website' | 'user'; sourceUrl?: string };
const companyFields: CompanyField[] = ['name', 'role', 'focus'];
const emptyCompany: CompanyDetails = { values: { name: '', role: '', focus: '' }, edited: [], website: '' };
const companyLimits: Record<CompanyField, number> = { name: 120, role: 120, focus: 200 };
const plainLine = 'in one plain line that starts with a letter or digit, without < > [ ] | * ` _ ~ \\ or character references such as &amp;';
const companyErrors: Record<CompanyField, string> = {
  name: `Company: use at most 120 characters ${plainLine}.`,
  role: `Role: use at most 120 characters ${plainLine}.`,
  focus: `What the company does: use at most 200 characters ${plainLine}. Describe the company in the third person (not starting with we, our or I) and leave out links.`,
};
const germanHint = 'This looks German. English is selected for this letter; edit the wording to English if needed.';
const noCompanyDescription = 'No company description was found in the posting. Type one, look up the company website, or generate a neutral letter without it.';
const text = (value: unknown) => typeof value === 'string' ? value.trim() : '';
function parseSuggestion(value: unknown): CompanySuggestion {
  const record: Record<string, unknown> = typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : {};
  const candidates = Array.isArray(record.websiteCandidates) ? record.websiteCandidates.map(text).filter(Boolean) : [];
  return { name: text(record.name), role: text(record.role), focus: text(record.focus), sourceText: text(record.sourceText), germanSection: record.germanSection === true, germanExcerpt: text(record.germanExcerpt), websiteCandidates: candidates };
}
// The host the lookup button names. Native validation decides whether it may be fetched.
function websiteHost(value: string) {
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 2048) return '';
  try { return new URL(trimmed.includes('://') ? trimmed : `https://${trimmed}`).hostname.replace(/\.$/, ''); }
  catch { return ''; }
}
// Fixed native messages of fetch_company_description (company_site.rs).
const websiteErrors: Record<string, string> = {
  company_url_invalid: 'Enter a public https address such as https://example.com.',
  company_url_refused: 'jobFinder only fetches public websites over HTTPS. Type the company description instead.',
  company_site_unreachable: 'The company website could not be reached. Type the company description instead.',
  company_site_unavailable: 'The company website did not return a page jobFinder can read. Type the company description instead.',
  company_site_empty: 'The page did not contain a company description. Type one instead.',
  cancelled: 'The website lookup was cancelled.',
  conflict: 'Other work is running. Wait for it to finish, then look up the website again.',
};
// The same normalisation as storage::validate_company_context.
const normalised = (field: CompanyField, value: string) => {
  const trimmed = value.trim();
  return field === 'focus' && trimmed.endsWith('.') ? trimmed.slice(0, -1).trimEnd() : trimmed;
};
// Mirrors company::plain_value and company::plain_focus.
function companyValueValid(field: CompanyField, value: string) {
  if (!value) return true;
  const plain = [...value].length <= companyLimits[field] && /^[\p{Alphabetic}\p{N}]/u.test(value)
    && !/[\p{Cc}\u2028\u2029<>[\]|*`_~\\]/u.test(value) && !/&[A-Za-z0-9#]+;/.test(value);
  if (!plain || field !== 'focus') return plain;
  const lower = value.toLowerCase();
  return !['we', 'our', 'i'].includes(lower.match(/^[\p{Alphabetic}\p{N}]*/u)![0]) && !lower.includes('http') && !lower.includes('www.');
}
// For an English letter, a prefilled Role or company
// phrase in the posting's language gets an advisory hint; it never blocks.
const germanWords = new Set(['und', 'für', 'mit', 'der', 'die', 'das', 'im', 'bei', 'oder', 'zur', 'zum']);
const germanStems = ['entwickler', 'ingenieur', 'leiter', 'berater', 'mitarbeiter', 'sachbearbeiter', 'referent', 'kaufmann', 'kauffrau',
  'fachinformatiker', 'informatiker', 'techniker', 'werkstudent', 'praktikant', 'betreuer', 'verkäufer', 'fachkraft', 'automationen'];
// Two to four of m, w, f, d, x, div, divers joined by '/', as company::gender_parts reads them.
const genderMarker = /(?:^|[^\p{L}])(?:[mwfdx]|div|divers)(?:\s*\/\s*(?:[mwfdx]|div|divers)){1,3}(?![\p{L}/])|\((?:\s*(?:all\s*genders|alle\s*geschlechter|gn\*?)\s*)\)/iu;
export function looksGerman(value: string) {
  const lower = value.toLowerCase();
  if (/[äöüß]/.test(lower) || genderMarker.test(value)) return true;
  const words = lower.match(/\p{L}+/gu) ?? [];
  return words.some(word => germanWords.has(word) || germanStems.some(stem => word.includes(stem)));
}
const describedBy = (...ids: (string | false | undefined)[]) => ids.filter(Boolean).join(' ') || undefined;
const generatedBy = (runId: string, provider?: string) => provider === 'local' ? `Generated by the built-in generator (Run ${runId}).`
  : provider === 'opencode' ? `Generated by OpenCode (Run ${runId}).` : `Generated by Run ${runId}.`;

function SplitDraftEditor({ documents, notice, renderDocument }: {
  documents: DirectResult[];
  notice: ReactNode;
  renderDocument: (document: DirectResult) => ReactNode;
}) {
  const [kind, setKind] = useState<DocumentKind | null>(null);
  const editor = useRef<HTMLDialogElement>(null);
  const title = useId();
  const editing = documents.find(document => document.kind === kind);
  return <>
    {!editing && notice}
    {documents.length > 0 && <div className="actions split-document-drafts">
      {documents.map(document => <button type="button" className="split-button split-secondary" key={document.kind} aria-haspopup="dialog" onClick={() => {
        flushSync(() => setKind(document.kind));
        editor.current?.showModal();
      }}>Open {documentName(document.kind)}</button>)}
    </div>}
    <dialog ref={editor} className="split-document-editor" aria-labelledby={title}
      onClose={() => { if (!editor.current?.open) setKind(null); }}>
      <div className="split-document-editor-heading">
        <h3 id={title}>{editing && `Edit ${documentName(editing.kind)}`}</h3>
        <button type="button" className="split-button split-secondary" onClick={() => editor.current?.close()}>Close editor</button>
      </div>
      {editing && <>{notice}{renderDocument(editing)}</>}
    </dialog>
  </>;
}

// App keeps selection, readiness and cross-workflow exclusion; this module keeps
// both authoring origins alive even when their workspace is not mounted.
export function useDocumentAuthoring({ evaluation, posting, paths, availability, defaultGenerator, blocked, split, onDocumentsChange, refreshActivity, refreshReadiness }: Options) {
  const [drafts, setDrafts] = useState<Record<Origin, Record<string, string>>>({ saved: {}, direct: {} });
  const [reviews, setReviews] = useState<Record<string, Review>>({});
  const { trackBuild, buildNotice } = useGeneratorBuild((key, id, status) => setReviews(previous => {
    const current = previous[key];
    if (current?.result?.id !== id) return previous;
    return { ...previous, [key]: { ...current, result: { ...current.result, status } } };
  }));
  const reviewEditedDuringRequest = useRef(false);
  const [notices, setNotices] = useState<Record<string, string>>({});
  const noticeVersions = useRef<Record<string, number>>({});
  const [pending, setPending] = useState<Pending | null>(null);
  const activeRequest = useRef<Pending | null>(null);
  const [replacements, setReplacements] = useState<Record<string, DocumentKind[]>>({});
  const [directResults, setDirectResults] = useState<Record<string, DirectResult[]>>({});
  const [printTarget, setPrintTarget] = useState<string | null>(null);
  const [output, setOutput] = useState<DocumentOutput>('both');
  // Per-generation override, kept per authoring context like drafts and notices.
  // Component state only: never saved and never in browser storage.
  const [generatorChoices, setGeneratorChoices] = useState<Record<string, DocumentGenerator>>({});
  const [shortForms, setShortForms] = useState<string[]>([]);
  const [languageChoice, setLanguageChoice] = useState<{ key: string; language: DocumentLanguage }>();
  const [languageCheck, setLanguageCheck] = useState<{ key: string; options?: LanguageOptions | null }>();
  const [languageRetry, setLanguageRetry] = useState(0);
  // Confirmed company details, per authoring context like the generator choice.
  const [companies, setCompanies] = useState<Record<string, CompanyDetails>>({});
  const suggestionRequests = useRef(new Set<string>());
  const resetVersions = useRef({ saved: 0, direct: 0 });
  const origin: Origin = evaluation?.posting === posting ? 'saved' : 'direct';
  const compact = split && origin === 'direct';
  const contextKey = origin === 'saved' ? `saved:${evaluation!.id}` : `direct:${posting}`;
  const version = resetVersions.current[origin];
  const isResetVersionCurrent = () => resetVersions.current[origin] === version;
  const replaceKinds = replacements[contextKey] ?? [];
  const busy = pending !== null;
  const workBusy = blocked || busy;
  const generator = generatorChoices[contextKey] ?? defaultGenerator;
  const documents: (DirectResult | GeneratedDocument)[] = origin === 'saved' ? evaluation!.documents : directResults[contextKey] ?? [];
  const models = useOpenCodeModels(availability.desktop && availability.opencodeReady, workBusy);
  const shortForm = shortForms.includes(contextKey);
  const setShortForm = (checked: boolean) => setShortForms(previous =>
    checked ? [...previous, contextKey] : previous.filter(key => key !== contextKey));
  // Same precedence as before the generator choice: the desktop requirement of
  // direct tailoring, then OpenCode readiness, then the remaining gates.
  const gate = origin === 'direct' && !availability.desktop ? availability.direct
    : generator === 'opencode' && !availability.opencodeReady ? (origin === 'saved' ? 'Connect OpenCode to generate documents' : 'Connect OpenCode to tailor documents')
    : generator === 'opencode' && models.gate ? models.gate
    : generator === 'opencode' && origin === 'direct' && !paths?.length ? 'Open Settings to configure your career materials first'
    : availability[origin];
  const languageKey = `${contextKey}@${version}`;
  const evaluationId = origin === 'saved' ? evaluation!.id : undefined;
  const checkLanguage = generator === 'algorithm' && availability.desktop && !gate && !!posting.trim();
  const options = languageCheck?.key === languageKey ? languageCheck.options : undefined;
  const preflightGate = checkLanguage && !options
    ? options === null ? 'Primary CV availability could not be checked.' : 'Checking posting language and Primary CVs…'
    : '';
  const override = languageChoice?.key === languageKey ? languageChoice.language : undefined;
  const language = override ?? options?.selected;
  const cvGate = language ? options?.[language] : undefined;
  useEffect(() => {
    if (!checkLanguage) return;
    let current = true;
    let revision = 0;
    function check() {
      const requested = ++revision;
      setLanguageCheck({ key: languageKey });
      void invoke<LanguageOptions>('document_language_options', { posting, evaluationId }).then(
        options => {
          if (current && requested === revision) setLanguageCheck({
            key: languageKey, options: options?.selected === 'english' || options?.selected === 'german' ? options : null,
          });
        },
        () => {
          if (current && requested === revision) setLanguageCheck({ key: languageKey, options: null });
        },
      );
    }
    // Don't read current CV files for each keystroke in a pasted posting.
    const timer = window.setTimeout(check, evaluationId ? 0 : 250);
    window.addEventListener('focus', check);
    return () => { current = false; window.clearTimeout(timer); window.removeEventListener('focus', check); };
  }, [checkLanguage, evaluationId, languageKey, languageRetry, posting]);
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
  const company = companies[contextKey] ?? emptyCompany;
  const companyName = normalised('name', company.values.name);
  const germanLetter = generator === 'algorithm' && language === 'german';
  const germanExcerpt = germanLetter ? company.suggestion?.germanExcerpt : undefined;
  const confirmedExcerpt = germanExcerpt && company.confirmedExcerpt === germanExcerpt ? germanExcerpt : undefined;
  const focusValue = germanLetter && !company.edited.includes('focus') ? '' : company.values.focus;
  const companyFocus = companyName ? normalised('focus', focusValue) : '';
  // The phrase field is disabled without a company name, so it is neither checked nor sent then.
  const companyProblems = companyFields.filter(field => (field !== 'focus' || companyName && !confirmedExcerpt) && !companyValueValid(field, normalised(field, field === 'focus' ? focusValue : company.values[field])));
  const companyPayload = (): CompanyPayload | undefined => {
    const role = normalised('role', company.values.role);
    const payload: CompanyPayload = {};
    if (companyName) payload.name = companyName;
    if (role) payload.role = role;
    if (confirmedExcerpt) {
      payload.focus = confirmedExcerpt;
      payload.source = 'posting_german_excerpt';
    } else if (companyFocus) {
      payload.focus = companyFocus;
      const site = company.websiteResult;
      if (site?.focus && companyFocus === normalised('focus', site.focus)) {
        payload.source = 'website';
        payload.sourceUrl = site.sourceUrl;
      } else payload.source = companyFocus === company.suggestion?.focus ? 'posting' : 'user';
    }
    return Object.keys(payload).length ? payload : undefined;
  };
  const updateCompany = (key: string, update: (current: CompanyDetails) => CompanyDetails) =>
    setCompanies(previous => ({ ...previous, [key]: update(previous[key] ?? emptyCompany) }));
  const setCompanyField = (field: CompanyField, value: string) => updateCompany(contextKey, current =>
    ({ ...current, confirmedExcerpt: field === 'role' ? current.confirmedExcerpt : undefined, values: { ...current.values, [field]: value }, edited: current.edited.includes(field) ? current.edited : [...current.edited, field] }));
  const website = company.website;
  const host = websiteHost(website);

  // Prefill from the posting. A suggestion never overwrites a field the user edited,
  // and nothing is requested where native calls are unavailable.
  async function suggestCompany(again = false) {
    const key = contextKey;
    const request = `${key}@${version}`;
    if (!availability.desktop || !posting.trim() || (!again && suggestionRequests.current.has(request))) return;
    suggestionRequests.current.add(request);
    let suggestion: CompanySuggestion;
    try { suggestion = parseSuggestion(await invoke('suggest_company_context', { posting })); }
    catch { return; }
    if (!isResetVersionCurrent()) return;
    setCompanies(previous => {
      const current = previous[key] ?? emptyCompany;
      const values = { ...current.values };
      companyFields.forEach(field => { if (!current.edited.includes(field) && suggestion[field]) values[field] = suggestion[field]; });
      const confirmedExcerpt = values.name === current.values.name && suggestion.germanExcerpt === current.confirmedExcerpt ? current.confirmedExcerpt : undefined;
      return { ...previous, [key]: { ...current, values, suggestion, confirmedExcerpt } };
    });
  }
  const suggestForSavedEvaluation = useEffectEvent(() => void suggestCompany());
  const savedContext = origin === 'saved' ? contextKey : null;
  useEffect(() => { if (savedContext) suggestForSavedEvaluation(); }, [savedContext, version, availability.desktop]);

  // The only way a website is requested: the user presses the button that names its host.
  // Only the address is sent. The result is an editable suggestion like the posting's.
  async function lookUpWebsite() {
    const key = contextKey;
    const requested = host;
    if (!availability.desktop || !requested || workBusy) return;
    const request = begin('website');
    if (!request) return;
    updateCompany(key, current => ({ ...current, websiteMessage: undefined }));
    try {
      const value: unknown = await invoke('fetch_company_description', { url: website.trim() });
      if (!isResetVersionCurrent()) return;
      const record: Record<string, unknown> = typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : {};
      const sourceUrl = text(record.sourceUrl);
      let shownHost = requested;
      try { shownHost = new URL(sourceUrl).hostname || requested; } catch { /* keep the requested host */ }
      const result: WebsiteResult = { focus: text(record.focus), sourceText: text(record.sourceText), sourceUrl, host: shownHost };
      const name = text(record.name);
      updateCompany(key, current => {
        const values = { ...current.values };
        if (!values.name.trim() && name) values.name = name;
        if (!current.edited.includes('focus') && result.focus) values.focus = result.focus;
        return { ...current, values, websiteResult: result };
      });
    } catch (error) {
      if (!isResetVersionCurrent()) return;
      const code = typeof error === 'object' && error !== null && 'code' in error ? error.code : undefined;
      const message = (typeof code === 'string' ? websiteErrors[code] : undefined) ?? websiteErrors.company_site_unreachable;
      updateCompany(key, current => ({ ...current, websiteMessage: message }));
    } finally { finish(request); }
  }

  function begin(action: Pending['action']) {
    if (activeRequest.current || blocked) return null;
    const request = { contextKey, version, action };
    reviewEditedDuringRequest.current = false;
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
    setReviews(previous => scope === 'all' ? {} : Object.fromEntries(Object.entries(previous).filter(([key]) => key.startsWith('direct:'))));
    setNotices(previous => scope === 'all' ? {} : Object.fromEntries(Object.entries(previous).filter(([key]) => key.startsWith('direct:'))));
    setReplacements({});
    setGeneratorChoices(previous => scope === 'all' ? {} : Object.fromEntries(Object.entries(previous).filter(([key]) => key.startsWith('direct:'))));
    setShortForms(previous => scope === 'all' ? [] : previous.filter(key => key.startsWith('direct:')));
    setLanguageChoice(previous => scope === 'saved' && previous?.key.startsWith('direct:') ? previous : undefined);
    setCompanies(previous => scope === 'all' ? {} : Object.fromEntries(Object.entries(previous).filter(([key]) => key.startsWith('direct:'))));
    if (scope === 'all') setDirectResults({});
  }

  function readinessRestored() {
    setNotices(previous => Object.fromEntries(Object.entries(previous).filter(([, notice]) => notice !== opencodeUnavailableNotice)));
  }

  function clearUnchangedDrafts(generated: (DirectDocument | GeneratedDocument)[], startingDrafts: Record<string, string>) {
    const letter = generated.find(document => document.kind === 'cover_letter');
    // A comment written during replacement still belongs to the text it was made on.
    const keep = reviewEditedDuringRequest.current && documents.find(document => document.kind === 'cover_letter');
    if (letter && !keep) {
      const key = keyFor(letter);
      setReviews(previous => {
        const { [key]: _, ...remaining } = previous;
        return remaining;
      });
    }
    setDrafts(previous => {
      const remaining = { ...previous[origin] };
      generated.forEach(document => {
        const key = keyFor(document);
        if (document === letter && keep) remaining[key] = remaining[keyFor(keep)] ?? keep.content;
        else if (remaining[key] === startingDrafts[key]) delete remaining[key];
      });
      return { ...previous, [origin]: remaining };
    });
  }

  async function generate(kinds: DocumentKind[], replaceExisting = false) {
    if (generationEligibility(kinds).disabled) return;
    const letter = kinds.includes('cover_letter');
    const request = begin('generate');
    if (!request) return;
    const requested = generator;
    const model = requested === 'opencode' && models.model ? { model: models.model } : {};
    const cvOptions = requested === 'algorithm' && kinds.includes('cv') && shortForm ? { shortForm: true } : {};
    const languageRequest = requested === 'algorithm' && override ? { documentLanguage: override } : {};
    let keepLanguage = false;
    if (shortForm) setShortForm(false);
    // Pressing Generate confirms the current company fields; only a letter uses them.
    const confirmed = letter ? companyPayload() : undefined;
    const companyRequest = confirmed ? { company: confirmed } : {};
    const startingDrafts = drafts[origin];
    if (origin === 'saved') setReplaceKinds([]);
    setNotice(origin === 'direct' ? 'Tailoring documents from the posting and your career materials...'
      : replaceExisting ? 'Replacing generated content from frozen snapshots...' : 'Generating from frozen snapshots...');
    try {
      if (origin === 'saved') {
        const documents = await invoke<GeneratedDocument[]>('generate_documents', { ...model, request: { evaluationId: evaluation!.id, kinds, replaceExisting, generator: requested, ...cvOptions, ...languageRequest, ...companyRequest } });
        if (!isResetVersionCurrent()) return;
        onDocumentsChange(evaluation!.id, previous => [...previous.filter(document => !documents.some(saved => saved.kind === document.kind)), ...documents]);
        clearUnchangedDrafts(documents, startingDrafts);
        setReplaceKinds([]);
        setNotice('Generated Documents saved. Original generated versions are retained with each editable document.');
        // Refresh failure cannot turn a committed generation into a failed save.
        try { await refreshActivity?.(evaluation!.id); }
        catch { setNotice('Generated Documents saved. Activity could not be refreshed; reload local history to inspect the generation Run.'); }
      } else {
        const result = await invoke<{ documents: DirectDocument[]; explanation: unknown }>('generate_documents_direct', { ...model, request: { posting, paths, kinds, generator: requested, ...cvOptions, ...languageRequest, ...companyRequest } });
        if (!isResetVersionCurrent()) return;
        const documents = result.documents.map(document => ({ ...document, explanation: result.explanation }));
        setDirectResults(previous => ({ ...previous, [contextKey]: [...(previous[contextKey] ?? []).filter(document => !documents.some(fresh => fresh.kind === document.kind)), ...documents] }));
        clearUnchangedDrafts(documents, startingDrafts);
        setNotice('Tailored drafts ready. They are not saved; copy or print them now. Run an Evaluation to save versioned documents.');
      }
    } catch (error) {
      if (!isResetVersionCurrent()) return;
      const code = typeof error === 'object' && error !== null && 'code' in error ? error.code : undefined;
      let failureNotice: string;
      if (code === 'model_unavailable') {
        failureNotice = 'Refresh OpenCode models and choose an available model and effort.';
      } else if (code === 'opencode_unavailable' || code === 'provider_error') {
        failureNotice = code === 'opencode_unavailable' ? opencodeUnavailableNotice
          : `The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry${origin === 'saved' ? '; existing documents and edits are preserved.' : '.'}`;
        void refreshReadiness().catch(() => {});
      } else if (typeof code === 'string' && builtInErrors.includes(code)) {
        const message = typeof error === 'object' && error !== null && 'message' in error ? error.message : undefined;
        failureNotice = (typeof message === 'string' && message ? message
          : 'The built-in generator could not produce the document. Check the Primary CV in Settings, then retry.')
          + (availability.opencodeReady ? ' You can switch the generator to OpenCode for this document.' : '');
      } else if (code === 'cancelled') {
        failureNotice = origin === 'saved' ? 'Document generation cancelled. Existing content remains unchanged.' : 'Document tailoring cancelled. Existing drafts remain unchanged.';
      } else if (origin === 'saved' && code === 'document_exists' && !replaceExisting) {
        keepLanguage = true;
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
          : requested === 'opencode' ? 'Check OpenCode readiness and the source boundary in Settings, then retry.'
          : 'The built-in generator could not produce the document. Check the Primary CV in Settings, then retry.';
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
    } finally {
      if (!keepLanguage && requested === 'algorithm') setLanguageChoice(current => current?.key === languageKey ? undefined : current);
      if (!keepLanguage && confirmed?.source === 'posting_german_excerpt' && isResetVersionCurrent()) {
        updateCompany(contextKey, current => ({ ...current, confirmedExcerpt: undefined }));
      }
      finish(request);
    }
  }

  async function cancel() {
    const request = activeRequest.current;
    if (!request || request.action === 'save' || request.action === 'feedback' || request.contextKey !== contextKey || request.version !== version) return;
    const lookup = request.action === 'website';
    const failed = 'Cancellation could not be requested. Wait for the current terminal outcome, then retry.';
    if (!lookup) setNotice(origin === 'saved' ? 'Cancelling document generation...' : 'Cancelling document tailoring...');
    try { await invoke('cancel_active_evaluation'); }
    catch {
      if (activeRequest.current !== request) return;
      if (lookup) updateCompany(request.contextKey, current => ({ ...current, websiteMessage: failed }));
      else setNotice(failed);
    }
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

  const feedbackGate = !availability.desktop ? 'Open the desktop app to apply feedback.'
    : !availability.opencodeReady ? 'Connect OpenCode in Settings to apply feedback.' : models.gate;
  const localRequest = pending?.contextKey === contextKey && pending.version === version;
  const setDraft = (key: string, value: string) => setDrafts(previous => ({ ...previous, [origin]: { ...previous[origin], [key]: value } }));

  async function submitReview(document: DirectDocument | GeneratedDocument, review: Review) {
    if (feedbackGate) return;
    const request = begin('feedback');
    if (!request) return;
    const key = keyFor(document);
    const before = { original: review.original, draft: editorText(draftFor(document)), comments: review.comments };
    const source = origin === 'saved' && 'id' in document ? { evaluationId, documentId: document.id } : { paths };
    setReviews(previous => ({ ...previous, [key]: { ...review, error: undefined } }));
    try {
      const feedback = await applyFeedback({ ...before, posting, ...source }, models.model);
      if (feedback.status === 'pending') trackBuild({ key, id: feedback.id });
      if (!isResetVersionCurrent()) return;
      const current = !reviewEditedDuringRequest.current;
      const result = { ...feedback, before, canUndo: current };
      if (current) setDraft(key, feedback.corrected);
      setReviews(previous => ({ ...previous, [key]: current
        ? { original: feedback.corrected, comments: [], result }
        : { ...previous[key], result, error: 'The letter or comments changed during review. Your newer edits were kept. Compare the returned correction below.' } }));
    } catch (error) {
      if (!isResetVersionCurrent()) return;
      // The native review command returns fixed, user-facing strings, not provider output.
      const message = typeof error === 'string' ? error
        : 'Feedback could not be applied. Your draft and comments are preserved. Check OpenCode in Settings, then retry.';
      setReviews(previous => ({ ...previous, [key]: { ...previous[key], error: message } }));
      if (error === 'OpenCode was not found.') void refreshReadiness().catch(() => {});
    } finally { finish(request); }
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
  const shortFormHint = `${gateId}-short-form`;
  const companyId = origin === 'saved' ? 'company' : 'direct-company';
  const companyInvalid = companyProblems.length > 0;
  function generationEligibility(kinds: DocumentKind[]) {
    const letter = kinds.includes('cover_letter');
    const blockedCv = generator === 'algorithm' && !!cvGate;
    return {
      disabled: workBusy || !availability.desktop || !!gate || !!preflightGate || blockedCv
        || (origin === 'saved' ? !evaluation : !paths || !posting.trim()) || (letter && companyInvalid),
      'aria-describedby': describedBy(!!gate && gateId, !!preflightGate && `${gateId}-language`,
        blockedCv && `${gateId}-cv`, compact && letter && companyInvalid && `${companyId}-error`),
    };
  }
  const englishLetter = generator === 'algorithm' && language !== 'german';
  const germanRole = englishLetter && looksGerman(company.values.role);
  const germanFocus = englishLetter && looksGerman(company.values.focus);
  const suggestion = company.suggestion;
  const websiteResult = company.websiteResult;
  const candidates = suggestion?.websiteCandidates ?? [];
  const lookingUp = pending?.contextKey === contextKey && pending.version === version && pending.action === 'website';
  const companyFieldset = <fieldset className="company-details">
    <legend>Company details for the cover letter</legend>
    <p className="helper">Suggested from the posting; edit anything that is wrong. Generating a cover letter uses these values for that letter only. They are not saved in your settings.</p>
    {englishLetter && suggestion?.germanSection && <p className="helper">English is selected for this letter.</p>}
    <label>Company<input value={company.values.name} disabled={workBusy} aria-invalid={companyProblems.includes('name')}
      aria-describedby={companyProblems.includes('name') ? `${companyId}-name-error` : undefined} onChange={event => setCompanyField('name', event.target.value)} /></label>
    {companyProblems.includes('name') && <p className="field-error" id={`${companyId}-name-error`}>{companyErrors.name}</p>}
    <label>Role<input value={company.values.role} disabled={workBusy} aria-invalid={companyProblems.includes('role')}
      aria-describedby={describedBy(companyProblems.includes('role') && `${companyId}-role-error`, germanRole && `${companyId}-role-german`)} onChange={event => setCompanyField('role', event.target.value)} /></label>
    {companyProblems.includes('role') && <p className="field-error" id={`${companyId}-role-error`}>{companyErrors.role}</p>}
    {germanRole && <p className="helper" id={`${companyId}-role-german`}>{germanHint}</p>}
    <label className="company-focus"><span>{companyName || 'Company'} …</span><input aria-label="What the company does" value={focusValue}
      disabled={workBusy || !companyName} aria-invalid={companyProblems.includes('focus')}
      aria-describedby={describedBy(!companyName ? `${companyId}-focus-hint` : companyProblems.includes('focus') && `${companyId}-focus-error`, germanFocus && `${companyId}-focus-german`)}
      onChange={event => setCompanyField('focus', event.target.value)} /></label>
    {!companyName && <p className="helper" id={`${companyId}-focus-hint`}>Enter the company name first; the letter completes the sentence “Company …”.</p>}
    {companyProblems.includes('focus') && <p className="field-error" id={`${companyId}-focus-error`}>{companyErrors.focus}</p>}
    {germanFocus && <p className="helper" id={`${companyId}-focus-german`}>{germanHint}</p>}
    {!confirmedExcerpt && companyName && companyFocus && !companyInvalid && <p className="helper company-preview">{germanLetter ? 'Company Description:' : 'The letter will say:'} {companyName} {companyFocus}.</p>}
    {germanExcerpt && <div className="company-source">
      <p className="helper">German excerpt from the posting:</p><blockquote>{germanExcerpt}</blockquote>
      <button type="button" disabled={workBusy} onClick={() => updateCompany(contextKey, current => ({
        ...current, confirmedExcerpt: confirmedExcerpt ? undefined : germanExcerpt,
      }))}>{confirmedExcerpt ? 'Remove German excerpt' : 'Use German excerpt'}</button>
    </div>}
    {germanLetter && suggestion && !germanExcerpt && !companyFocus && <p className="helper">No German company excerpt was found. Type a German description or leave it blank.</p>}
    {!germanLetter && !companyFocus && (suggestion?.sourceText
      ? <div className="company-source"><p className="helper">From the posting:</p><blockquote>{suggestion.sourceText}</blockquote></div>
      : suggestion && <p className="helper">{noCompanyDescription}</p>)}
    {!germanLetter && websiteResult?.sourceText && <div className="company-source"><p className="helper">From {websiteResult.host}:</p><blockquote>{websiteResult.sourceText}</blockquote></div>}
    <div className="actions"><button type="button" onClick={() => void suggestCompany(true)} disabled={!availability.desktop || !posting.trim() || workBusy}>Fill from posting</button></div>
    {!germanLetter && <div className="company-website">
      <label>Company website<input value={website} disabled={workBusy} inputMode="url" placeholder="https://example.com"
        aria-describedby={host ? `${companyId}-website-hint` : undefined} onChange={event => updateCompany(contextKey, current => ({ ...current, website: event.target.value }))} /></label>
      {candidates.length > 0 && <div className="company-candidates" role="group" aria-label="Links in the posting"><span className="helper">Links in the posting:</span>
        {candidates.map(candidate => <button type="button" key={candidate} disabled={workBusy}
          onClick={() => updateCompany(contextKey, current => ({ ...current, website: candidate }))}>{candidate}</button>)}</div>}
      {host && <p className="helper" id={`${companyId}-website-hint`}>jobFinder requests the public page at {host}. No career text and no posting text is sent.</p>}
      <div className="actions">
        <button type="button" onClick={() => void lookUpWebsite()} disabled={!availability.desktop || !host || workBusy}>{host ? `Fetch description from ${host}` : 'Fetch description from the website'}</button>
        {lookingUp && <button type="button" onClick={() => void cancel()} disabled={!availability.desktop}>Cancel website lookup</button>}
      </div>
      {lookingUp && <p className="helper" role="status">Requesting the public page at {host}...</p>}
      {company.websiteMessage && <p className="field-error" role="alert">{company.websiteMessage}</p>}
    </div>}
  </fieldset>;
  const generatorControl = <label className="document-generator">{compact ? 'Generator' : 'Generator for this document'}
    <select value={generator} disabled={workBusy}
      onChange={event => {
        const value = event.target.value as DocumentGenerator;
        if (value !== 'algorithm' && shortForm) setShortForm(false);
        if (value !== 'algorithm') {
          setLanguageChoice(undefined);
          setLanguageCheck(undefined);
        }
        setGeneratorChoices(previous => ({ ...previous, [contextKey]: value }));
      }}>
      {(Object.keys(generatorLabels) as DocumentGenerator[]).map(id => <option key={id} value={id}>{compact && id === 'algorithm' ? 'Built-in' : generatorLabels[id]}</option>)}
    </select>
  </label>;
  const modelControl = generator === 'opencode' ? models.trigger
    : !documents.some(document => document.kind === 'cover_letter') && models.feedbackTrigger;
  const showLanguageStatus = generator === 'algorithm' && (!compact || checkLanguage);
  const languageControl = generator === 'algorithm' && <label>{compact ? 'Language' : 'Document Language'}
    <select value={language ?? ''} disabled={workBusy || !checkLanguage || !options}
      aria-describedby={describedBy(showLanguageStatus && `${gateId}-language`, !!cvGate && `${gateId}-cv`)}
      onChange={event => setLanguageChoice({ key: languageKey, language: event.target.value === 'german' ? 'german' : 'english' })}>
      {!language && <option value="" disabled>Select a language</option>}
      <option value="english">English</option><option value="german">German</option>
    </select>
  </label>;
  const languageStatus = showLanguageStatus && <>
    <p className="helper" id={`${gateId}-language`}>{preflightGate ||
      (options ? options.detected ? 'Detected from the posting.' : 'Not detected.' : 'Paste a posting to detect its language.')}</p>
    {checkLanguage && options === null && <button type="button" disabled={workBusy} onClick={() => {
      setLanguageCheck({ key: languageKey });
      setLanguageRetry(retry => retry + 1);
    }}>Recheck Primary CVs</button>}
    {cvGate && <p className="field-error" id={`${gateId}-cv`}>{cvGate}</p>}
  </>;
  const shortFormControl = generator === 'algorithm' && <div className="document-short-form">
    <label><input type="checkbox" checked={shortForm} disabled={!!gate || !!cvGate || !availability.desktop || workBusy}
      aria-describedby={shortFormHint} onChange={event => setShortForm(event.target.checked)} /> Short form</label>
    <p className="helper" id={shortFormHint}>Keeps at least one line per job and removes unmatched bullets, projects, and skills.</p>
  </div>;
  const gateMessage = gate && <p className="helper" id={gateId}>{gate}.{origin === 'saved' ? ' The accepted report and Confirmations remain available.' : ''}</p>;
  const cancelGeneration = localRequest && pending.action === 'generate' && <button type="button" onClick={() => void cancel()} disabled={!availability.desktop}>Cancel {origin === 'saved' ? 'generation' : 'tailoring'}</button>;
  const statusNotice = notice && (origin === 'direct' || replaceKinds.length === 0) && <p className="helper" role="status">{notice}</p>;
  function documentEditor(document: DirectResult | GeneratedDocument) {
    const draft = draftFor(document);
    const key = keyFor(document);
    const label = documentName(document.kind);
    const run = 'id' in document && document.generationRunId ? evaluation?.runs?.find(item => item.id === document.generationRunId) : undefined;
    // Saved documents read the explanation their generation Run recorded; documents from before it have none.
    const explanation = 'id' in document ? decodeExplanation(run?.diagnostics?.find(diagnostic => diagnostic.kind === 'document_explanation')?.content) : document.explanation;
    const editorLabel = `${origin === 'direct' ? 'Tailored ' : ''}${label}`;
    const provenance = origin === 'saved' && 'id' in document && <p className="helper">{document.generationRunId ? generatedBy(document.generationRunId, run?.provider) : 'Generation Run unavailable for this older document.'}</p>;
    const actions = <>
      {origin === 'saved' && 'id' in document && <button type="button" onClick={() => void save(document)} disabled={!availability.desktop || workBusy || !(key in drafts.saved)}>Save {label}</button>}
      <button type="button" onClick={() => void copy(document)}>Copy {label}</button>
      <button type="button" className="primary" onClick={() => print(document)} disabled={workBusy || !draft.trim()}>Print / Save as PDF</button>
    </>;
    const letter = document.kind === 'cover_letter';
    const review = reviews[key] ?? { original: editorText(origin === 'saved' && 'generatedContent' in document ? document.generatedContent : document.content), comments: [] };
    return <section className={`generated-document document-workspace${letter ? ' letter-workspace' : ''}`} key={key}>
      {letter ? <>
        {provenance}
        <DocumentReview key={version} label={editorLabel} draft={editorText(draft)} review={review} busy={workBusy} applying={localRequest && pending.action === 'feedback'} gate={feedbackGate} modelPicker={models.feedbackTrigger}
          onEdit={(updated, value) => {
            if (localRequest) reviewEditedDuringRequest.current = true;
            setReviews(previous => ({ ...previous, [key]: updated }));
            if (value !== undefined) setDraft(key, value);
          }}
          onApply={() => void submitReview(document, review)}>{actions}</DocumentReview>
      </> : <div>
        {provenance}
        <label>{label}<textarea aria-label={editorLabel} value={draft} onChange={event => setDraft(key, event.target.value)} /></label>
        <div className="actions">{actions}</div>
      </div>}
      <DocumentPreview markdown={draft} label={label} printable={compact || document === activePrintDocument} />
      <DocumentExplanation kind={document.kind} explanation={explanation} />
    </section>;
  }
  const selectedKinds: DocumentKind[] = documentOutputs[output].kinds;
  const includesLetter = selectedKinds.includes('cover_letter');
  const showShortForm = selectedKinds.includes('cv') && shortFormControl;
  const replacesDraft = documents.some(document => selectedKinds.includes(document.kind));
  const workspace = <section className={`generated-documents${origin === 'direct' ? ' direct-documents' : ''}`} aria-label={origin === 'saved' ? 'Generated documents' : 'Tailored documents'}>
    {compact ? <>
      {models.picker}
      <label>Output<select value={output} disabled={workBusy} onChange={event => setOutput(event.target.value as DocumentOutput)}>
        {(Object.keys(documentOutputs) as DocumentOutput[]).map(id => <option key={id} value={id}>{documentOutputs[id].label}</option>)}
      </select></label>
      <div className="split-document-options">{languageControl}{generatorControl}</div>
      {languageStatus}
      {(showShortForm || modelControl) && <details className="split-document-disclosure">
        <summary>Tailoring options</summary>
        {showShortForm}
        {modelControl}
      </details>}
      {includesLetter && <details className="split-document-disclosure">
        <summary>Company details</summary>
        {companyFieldset}
      </details>}
      {includesLetter && companyInvalid && <p className="field-error" id={`${companyId}-error`}>Check Company details before generating a cover letter.</p>}
      {gateMessage}
      <div className="actions split-document-generate">
        {replacesDraft && <p className="helper">Copy or print any edits you want to keep before replacing selected drafts.</p>}
        <button type="button" className="split-button split-primary" {...generationEligibility(selectedKinds)} onClick={() => void generate(selectedKinds)}>
          {replacesDraft ? 'Replace selected' : 'Generate'}
        </button>
        {cancelGeneration}
      </div>
      <SplitDraftEditor key={languageKey} documents={documents} notice={statusNotice} renderDocument={documentEditor} />
    </> : <>
      <h3>{origin === 'saved' ? 'Generated documents' : 'Tailor a CV / cover letter — no evaluation needed'}</h3>
      {origin === 'saved' && <p className="helper">{generator === 'opencode' ? 'OpenCode is required only for documents.' : 'Documents are composed on this device from your Primary CV.'} Generate from this Evaluation’s accepted report and frozen snapshots. Documents stay editable here; generation never writes source material.</p>}
      {generatorControl}
      {models.picker}
      {modelControl}
      {generator === 'algorithm' && <div>{languageControl}{languageStatus}</div>}
      {companyFieldset}
      {shortFormControl}
      {gateMessage}
      <div className="actions" title={gate}>
        {(['cv', 'cover_letter', 'both'] as const).map(id => {
          const { kinds } = documentOutputs[id];
          return <button type="button" key={id} {...generationEligibility(kinds)} title={gate} onClick={() => void generate(kinds)}>
            Generate {origin === 'direct' ? 'tailored ' : ''}{id === 'both' ? id : documentName(id)}
          </button>;
        })}
        {cancelGeneration}
      </div>
      {origin === 'saved' && replaceKinds.length > 0 && <div className="document-replace"><p className="history-notice" role="status">{notice}</p>
        <button type="button" {...generationEligibility(replaceKinds)} title={gate} onClick={() => void generate(replaceKinds, true)}>Replace {replaceKinds.length === 2 ? 'both' : documentName(replaceKinds[0])}</button></div>}
      {statusNotice}
      {documents.map(documentEditor)}
    </>}
  </section>;
  const savedCv = evaluation?.documents.find(document => document.kind === 'cv');
  return { busy, workspace, buildNotice, reset, readinessRestored, suggestCompany: () => void suggestCompany(), cvMarkdown: savedCv ? drafts.saved[`saved:${evaluation!.id}:${savedCv.id}`] ?? savedCv.content : undefined };
}
