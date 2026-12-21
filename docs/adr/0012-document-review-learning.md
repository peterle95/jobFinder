# Document Reviews can change the generator itself

The Feedback Harness uses a coding agent to correct general defects in the Document Generator's source and regression tests, rather than asking a model to compensate for the same defect on every generation. It keeps personal choices as reversible Writing Preferences and one-off corrections in the reviewed document. This lets the built-in generator improve while keeping one applicant's choices out of shared defaults.

## Consequences

- One explicit submission covers comments, direct edits and deletions. The harness revises the document, infers which changes are reusable, checks generator changes against the Scorecard and reports the results.
- For example, a broken first-person verb form calls for a general fix. Omitting an enclosure can be a Writing Preference; correcting a particular employer's name need not affect any other letter.
- The first implementation covers English and German cover letters. The same review concepts extend to Tailored CVs subject to their existing restrictions on wording and claims.
- The Example Set stays fictional. A regression case must reproduce the defect without copying the user's Career Materials into the repository.

## Review and reuse

The user selects text and comments in a sidebar, edits the letter directly or deletes text. Highlights and comments are separate from the letter. **Apply feedback** explicitly sends the reviewed letter, its feedback and relevant supporting evidence to OpenCode, even if the original letter was composed locally. This is separate from selecting a Document Generator; there is no automatic switch to OpenCode during generation.

The harness investigates the cause beyond the marked passage. It can correct related instances, but presents unrelated improvements as suggestions. Learning History links each outcome to its Document Review, including unresolved defects and the status of each Writing Preference.

This amends [ADR 0011](0011-built-in-default-document-generator.md) for cover letters: the built-in generator may change grammatical form, tense and person and combine supported statements while preserving factual meaning. For example, “utilizing” can become “I utilize”; an education period cannot become a new degree claim on the strength of feedback. The Primary CV stays read-only and the Tailored CV wording rule still applies.

## Where improvements take effect

Standard mode supports review, immediate corrections and reversible Writing Preferences. Development mode additionally targets a configured jobFinder source checkout, distinct from the read-only Repository. The coding agent fixes the underlying generator logic, adds regression coverage, runs the Scorecard and rebuilds the application. Editing Rust source alone does not change the running binary.

If verification fails, discard the failing source changes and retry up to three times. If retries are exhausted, record the unresolved defect. A failed generator improvement does not undo the current letter's corrections or successful personal learning.

The corrected letter appears as a draft with comparison and undo. Save retains its existing meaning. Writing Preferences persist locally across applications, scoped to English, German or both. Undoing a draft revision and forgetting a preference are independent actions.

Development mode tests proposed changes in an isolated Git worktree. Only verified changes go back to the configured checkout, without committing or pushing them. A successful build tells the user where to restart; the running editing session is never replaced automatically. The coding step receives a language and descriptions selected from a fixed vocabulary of general defects rather than the applicant's text.
