# jobFinder

jobFinder evaluates manually entered job postings against user-selected, read-only career materials. It stores local evaluation history and optionally generated Markdown application documents.

## Language

**Evaluation**:
The immutable record of one submitted job posting, its selected input-file snapshots, and its accepted final report. An Evaluation can have several Runs.
_Avoid_: Job, request, session

**Run**:
One attempt to evaluate, recalculate, or generate documents for an Evaluation, retaining its purpose, request description, model identity, lifecycle, and diagnostics. An Evaluation retry links to an Evaluation Run; document generation links to the report-producing Run it used. A generation Run can record an unsuccessful terminal outcome without producing or replacing a Generated Document.
_Avoid_: Evaluation attempt, execution

**Generated Document**:
An editable, single-column Markdown CV or cover letter produced for an Evaluation from its accepted report and frozen snapshots, foregrounding evidence for high-weight criteria without inventing facts.
_Avoid_: File, attachment

**Tailored CV**:
The CV Generated Document. It keeps all Primary CV content and only reorders it within sections so evidence for the posting comes first; it never adds or rewords a claim.
_Avoid_: Filtered CV, resume

**Short form**:
The opt-in variant of a Tailored CV, chosen for one generation, that drops unmatched content while keeping at least one line for every job.
_Avoid_: Compact CV, summary CV

**Document Generator**:
The component that writes Generated Documents: either the built-in algorithm (the default, which composes them on the device using the Primary CV) or OpenCode. The default is chosen in Settings and can be overridden for one document; there is no automatic fallback between them.
_Avoid_: Engine, writer, model

**Primary CV**:
The Career Materials file the user designates in Settings as the wording source of Generated Documents in one Document Language. There is at most one Primary CV per Document Language.
_Avoid_: Main CV, master CV, first file

**Document Language**:
The language, English or German, that a Generated Document is written in. It follows the posting's language unless the user overrides it for one generation. It is never silently swapped: without a Primary CV in that language, generation is blocked.
_Avoid_: Locale, output language, translation

**Company Description**:
A short third-person phrase, seen and confirmed by the user, that completes "{Company} …" in a cover letter. It is taken from the posting's company section or the company website, or typed by the user; it is used for one generation only and never saved as a setting.
_Avoid_: Company profile, about text, summary

**Matched Technology**:
A technology from jobFinder's built-in list that both the posting's requirements and the Primary CV name. The built-in cover letter names up to three in its opening.
_Avoid_: Skill, keyword, tag

**Prepared Paragraph**:
A short passage the user writes once in their own words and tags with the situations and Document Language it fits. The built-in cover letter may use it word for word, never altered.
_Avoid_: Snippet, template, boilerplate

**Document Review**:
The comments on selected passages, direct edits and deletions a user submits together for one Generated Document. A correction can apply only to that document, express a Writing Preference or reveal a defect in the Document Generator.
_Avoid_: Rating, Confirmation

**Writing Preference**:
A reusable choice about wording, content or structure learned from a user's Document Review. The user can inspect, change or forget it; it does not establish a qualification.
_Avoid_: Remembered Qualification, Prepared Paragraph

**Feedback Harness**:
The process that revises a Generated Document from a Document Review, distinguishes personal choices from general defects and reports what it changed for future documents.
_Avoid_: Scorecard, Document Generator

**Learning History**:
The record of what the Feedback Harness learned or could not resolve, linked to the originating Document Review. It distinguishes a user's Writing Preferences from changes to the Document Generator.
_Avoid_: Run history, edit history

**Example Set**:
The fixed collection of postings, fictional Primary CVs, Evaluations and hand-written expected answers that every built-in Document Generator version is judged against. It never contains the user's real Career Materials.
_Avoid_: Test data, samples, corpus

**Scorecard**:
The named checks, each with a threshold, that every Generated Document produced from the Example Set must pass.
_Avoid_: Metrics, benchmark, rubric

**Criterion**:
A visible, weighted part of an Evaluation score that records whether the available evidence meets, partially meets, misses, leaves unknown, or conflicts with a job requirement.
_Avoid_: Signal, factor

**Evidence**:
A traceable local-source excerpt or linked web source that supports a Criterion. Absence of Evidence is unknown, not evidence of absence.
_Avoid_: Proof, citation

**Repository**:
The read-only Obsidian vault directory that forms the source boundary for an Evaluation. It must stay outside the writable working directory.
_Avoid_: Vault, obsidian folder

**Career Materials**:
The read-only input files (for example the CV) selected from outside the writable working directory and snapshotted into an Evaluation.
_Avoid_: CV, sources, attachments

**Confirmation**:
A per-item have / partially-have / have-not verdict the user records on an Uncertainty or Actions item inside an Evaluation. Partially-have earns half the credit of have. Confirmations feed a recalculated Run; they never edit a sealed report.
_Avoid_: Vote, acknowledgement

**Remembered Qualification**:
A persisted Confirmation describing a qualification and the user's Have / Partially have / Have not verdict, reusable in later Evaluations with its original statement retained. Equivalent or broader positive qualifications may support all or part of a requirement together with other positive qualifications, without changing their saved verdicts; latest verdict for the same statement wins.
_Avoid_: Memory, profile, preference
