import { ruleLabels } from './writingPreferences';

// "What went into this document" (plan section 2.5): the document_explanation
// a generation Run recorded. Anything missing or malformed shows nothing.
type Company = { name: string | null; role: string | null; focus: string | null; source: string | null; sourceUrl: string | null };
// How a quoted CV line was selected, as recorded by current Runs. Legacy
// stored explanations may carry other values (such as 'company'); those
// are handled leniently in parseCoverLetter and never count as
// requirement-matched (only exact 'requirement' does).
type MatchedKind = 'requirement' | 'fallback';
type LetterLine = { text: string; job: string | null; matched: MatchedKind; companyMatched: boolean; requirement: string | null };
type PreparedParagraph = { title: string; slot: string };
type CoverLetter = { form: string; lines: LetterLine[]; dropped: number; technologies: string[]; preparedParagraphs: PreparedParagraph[]; warnings: string[]; appliedRules: string[] };
type Requirement = { title: string; status: string; evidence: { job: string | null; text: string }[] };
type Explanation = { generator: 'algorithm' | 'opencode'; company: Company | null; coverLetter: CoverLetter | null; cv: { requirements: Requirement[] } | null; truncated: boolean };

const record = (value: unknown): Record<string, unknown> | null => typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null;
const optionalText = (value: unknown) => typeof value === 'string' && value ? value : null;
const list = <T,>(value: unknown, item: (value: Record<string, unknown>) => T | null): T[] | null => {
  if (!Array.isArray(value)) return null;
  const items = value.map(entry => { const fields = record(entry); return fields && item(fields); });
  return items.every(entry => entry !== null) ? items as T[] : null;
};

function parseCompany(value: unknown): Company | null {
  const fields = record(value);
  return fields && { name: optionalText(fields.name), role: optionalText(fields.role), focus: optionalText(fields.focus), source: optionalText(fields.source), sourceUrl: optionalText(fields.sourceUrl) };
}

function parseCoverLetter(value: unknown): CoverLetter | null {
  const fields = record(value);
  if (!fields || typeof fields.form !== 'string' || typeof fields.dropped !== 'number') return null;
  const lines = list(fields.lines, line => typeof line.text === 'string' && typeof line.matched === 'string'
    ? { text: line.text, job: optionalText(line.job), matched: line.matched === 'requirement' ? 'requirement' as const : 'fallback' as const, companyMatched: line.matched === 'company', requirement: optionalText(line.requirement) } : null);
  // Recorded since documents.algorithm.v3; older Runs and malformed values show none.
  const technologies = Array.isArray(fields.technologies) && fields.technologies.every(name => typeof name === 'string' && name) ? fields.technologies as string[] : [];
  // Recorded since documents.algorithm.v4 and omitted when empty; older Runs
  // have no field and malformed entries count as none used.
  const preparedParagraphs = Array.isArray(fields.preparedParagraphs) ? fields.preparedParagraphs.flatMap(entry => {
    const paragraph = record(entry);
    return paragraph && typeof paragraph.title === 'string' && typeof paragraph.slot === 'string'
      ? [{ title: paragraph.title, slot: paragraph.slot }] : [];
  }) : [];
  const warnings = Array.isArray(fields.warnings) ? fields.warnings.filter((warning): warning is string => typeof warning === 'string') : [];
  const appliedRules = Array.isArray(fields.appliedRules) ? fields.appliedRules.filter((id): id is string => typeof id === 'string' && Object.hasOwn(ruleLabels, id)) : [];
  return lines && { form: fields.form, lines, dropped: fields.dropped, technologies, preparedParagraphs, warnings, appliedRules };
}

function parseCv(value: unknown): Explanation['cv'] {
  const requirements = list(record(value)?.requirements, requirement => {
    const evidence = list(requirement.evidence, item => typeof item.text === 'string' ? { job: optionalText(item.job), text: item.text } : null);
    return typeof requirement.title === 'string' && typeof requirement.status === 'string' && evidence ? { title: requirement.title, status: requirement.status, evidence } : null;
  });
  return requirements && { requirements };
}

/** Version 1 of the shape frozen_documents.rs records; anything else is ignored. */
export function parseExplanation(value: unknown): Explanation | null {
  const fields = record(value);
  if (!fields || fields.version !== 1 || (fields.generator !== 'algorithm' && fields.generator !== 'opencode')) return null;
  return { generator: fields.generator, company: parseCompany(fields.company), coverLetter: parseCoverLetter(fields.coverLetter), cv: parseCv(fields.cv), truncated: fields.truncated === true };
}

/** A Run diagnostic's content: UTF-8 JSON bytes. */
export function decodeExplanation(content: unknown): unknown {
  if (!Array.isArray(content)) return null;
  try { return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array(content))); }
  catch { return null; }
}

function sourceLabel(company: Company) {
  if (company.source === 'posting' || company.source === 'posting_german_excerpt') return 'from the posting';
  if (company.source === 'user') return 'typed by you';
  if (company.source === 'website') {
    try { return `from ${new URL(company.sourceUrl ?? '').hostname}`; }
    catch { return 'from the company website'; }
  }
  return null;
}

function CompanyFacts({ company }: { company: Company }) {
  const source = sourceLabel(company);
  if (!company.name && !company.role && !company.focus) return null;
  return <><h5>Company details</h5><ul>
    {company.name && <li>Company: {company.name}</li>}
    {company.role && <li>Role: {company.role}</li>}
    {company.focus && <li>{company.source === 'posting_german_excerpt' ? 'German excerpt:' : 'What the company does:'} {company.focus}{source && <span className="helper"> ({source})</span>}</li>}
  </ul></>;
}

const statusLabels: Record<string, string> = { meets: 'meets', partially_meets: 'partially meets', misses: 'misses', unknown: 'unknown', conflicts: 'conflicts', direct: 'from the posting' };

export default function DocumentExplanation({ kind, explanation }: { kind: 'cv' | 'cover_letter'; explanation: unknown }) {
  const parsed = parseExplanation(explanation);
  if (!parsed) return null;
  let body;
  if (parsed.generator === 'opencode') {
    body = <><p className="helper">Written by OpenCode. jobFinder cannot observe which CV lines OpenCode used.</p>
      {kind === 'cover_letter' && parsed.company && <CompanyFacts company={parsed.company} />}</>;
  } else if (kind === 'cover_letter' && parsed.coverLetter) {
    const letter = parsed.coverLetter;
    body = <>
      {parsed.company && <CompanyFacts company={parsed.company} />}
      {letter.appliedRules.length > 0 && <><h5>Writing Preferences applied</h5>
        <ul>{letter.appliedRules.map(rule => <li key={rule}>{ruleLabels[rule]}</li>)}</ul></>}
      {letter.form === 'neutral' && <p className="helper">No company description was used.</p>}
      {letter.form === 'company' && <p className="helper">No CV line matched the company description.</p>}
      {letter.technologies.length > 0 && <p>Technologies in the opening (named in the posting and in your CV): {letter.technologies.join(', ')}</p>}
      <h5>Lines from your CV</h5>
      {letter.lines.length ? <ul>{letter.lines.map((line, index) => <li key={index}>
        <span>{line.text}</span>
        <span className="helper"> From: {line.job ?? 'your Primary CV'}. {line.companyMatched ? 'Matches the company description.' : line.matched === 'fallback' ? 'Not matched to a posting requirement.' : line.requirement ? `Matches: ${line.requirement}.` : ''}</span>
      </li>)}</ul> : <p className="helper">No CV lines were quoted.</p>}
      {letter.dropped > 0 && <p className="helper">{letter.dropped} further {letter.dropped === 1 ? 'line was' : 'lines were'} left out to keep the letter on one page.</p>}
    </>;
  } else if (kind === 'cv' && parsed.cv) {
    body = <>
      <h5>Requirements and the CV lines selected for them</h5>
      <ul>{parsed.cv.requirements.map((requirement, index) => <li key={index}>
        <span>{requirement.title}</span><span className="helper"> ({statusLabels[requirement.status] ?? requirement.status})</span>
        {requirement.evidence.length ? <ul>{requirement.evidence.map((item, line) => <li key={line}>{item.text}{item.job && <span className="helper"> From: {item.job}.</span>}</li>)}</ul>
          : <p className="helper">Not covered by a CV line.</p>}
      </li>)}</ul>
      {parsed.truncated && <p className="helper">Some CV lines were left out of this explanation to keep it small.</p>}
    </>;
  } else return null;
  // Fallback lines are CV lines but not requirement evidence, so they do not
  // suppress the hint; the wording only claims that nothing matched.
  const showPreparedHint = parsed.generator === 'algorithm' && kind === 'cover_letter' && parsed.coverLetter !== null
    && parsed.coverLetter.lines.filter(line => line.matched === 'requirement').length === 0
    && parsed.coverLetter.preparedParagraphs.length === 0;
  return <>
    {parsed.generator === 'algorithm' && kind === 'cover_letter' && parsed.coverLetter?.warnings.map((warning, index) =>
      <p className="helper" role="status" key={index}>{warning}</p>)}
    {showPreparedHint && <p className="helper">No CV lines matched the posting requirements, so this letter is short. You can lengthen a built-in cover letter with Prepared Paragraphs: set them up in Settings under Prepared Paragraphs (optional).</p>}
    <details className="document-explanation"><summary>What went into this document</summary>{body}</details>
  </>;
}
