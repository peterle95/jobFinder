# jobFinder

jobFinder evaluates manually entered job postings against user-selected, read-only career materials. It stores local evaluation history and optionally generated Markdown application documents.

## Language

**Evaluation**:
The immutable record of one submitted job posting, its selected input-file snapshots, and its accepted final report. An Evaluation can have several Runs.
_Avoid_: Job, request, session

**Run**:
One attempt to process an Evaluation through OpenCode, retaining its specific prompt, model, effort, lifecycle, and diagnostics. A retry is a new Run linked to the prior Run.
_Avoid_: Evaluation attempt, execution

**Generated Document**:
An editable Markdown CV or cover letter produced for an Evaluation.
_Avoid_: File, attachment

**Criterion**:
A visible, weighted part of an Evaluation score that records whether the available evidence meets, partially meets, misses, leaves unknown, or conflicts with a job requirement.
_Avoid_: Signal, factor

**Evidence**:
A traceable local-source excerpt or linked web source that supports a Criterion. Absence of Evidence is unknown, not evidence of absence.
_Avoid_: Proof, citation

**Quality Review**:
A human assessment of an Evaluation or Generated Document, recording quality scores, notes, timing, generation strategy, and the exact output reviewed. Multiple Quality Reviews may be linked to one Evaluation.
_Avoid_: Feedback, rating, benchmark result

**Quality Benchmark**:
The versioned set of Quality Reviews used to compare generation strategies while protecting Evaluation accuracy and Generated Document factuality, relevance, and usability.
_Avoid_: Test fixture, sample output
