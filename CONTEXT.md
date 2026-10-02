# jobFinder

jobFinder evaluates manually entered job postings against user-selected, read-only career materials. It stores local evaluation history and optionally generated Markdown application documents.

## Language

**Evaluation**:
The immutable record of one submitted job posting, its selected input-file snapshots, and its accepted final report. An Evaluation can have several Runs.
_Avoid_: Job, request, session

**Run**:
One attempt to process an Evaluation, retaining its request description, decision-engine identity, lifecycle, and diagnostics. A retry is a new Run linked to the prior Run.
_Avoid_: Evaluation attempt, execution

**Generated Document**:
An editable, single-column Markdown CV or cover letter produced for an Evaluation from its accepted report and frozen snapshots, foregrounding evidence for high-weight criteria without inventing facts.
_Avoid_: File, attachment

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
A persisted Confirmation (normalized statement, have / partially-have / have-not, timestamp) that future Evaluations can match by exact or confidently equivalent meaning, retaining the supporting statement in the report. Unresolved related statements can be suggested for confirmation. Latest verdict for the same normalized statement wins; no verdict history is kept.
_Avoid_: Memory, profile, preference
