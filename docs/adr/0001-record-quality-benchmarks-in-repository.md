# Record Quality Benchmarks in the Configured Repository

Status: accepted

Quality comparisons need durable context that a later agent can inspect without database access. The app will write human-authored Quality Reviews beneath `docs/quality-reviews/` in the configured repository, only after showing the exact paths and receiving confirmation; the repository is not required to be a Git checkout. Reviews preserve the reviewed inputs, output, prompt, raw response, timing, strategy metadata, scores, and notes, with separate linked records for an Evaluation and its Generated Documents.

## Considered Options

- Store reviews only in PostgreSQL: rejected because they would be harder for agents and repository tooling to inspect.
- Write to the working directory: rejected because the configured repository is the durable project context.
- Write silently to arbitrary paths: rejected because repository writes are a new trust boundary and must be visible and confirmed.

## Consequences

- The app needs an explicit, safe write-target policy distinct from read-only source authorization.
- The first benchmark should contain 3-5 representative cases and can grow through optional review prompts.
- Candidate performance changes must be compared on latency, tail latency, automated validity, and human quality; no candidate replaces the current path after speed alone.
- The internal meaning of the slower option remains an experiment outcome, not a fixed architectural choice.
