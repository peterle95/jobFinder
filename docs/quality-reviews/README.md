# Quality Reviews

The application writes human-reviewed benchmark records here after showing the exact destination and receiving confirmation. The configured repository does not need to be a Git checkout.

## Layout

- `index.md` lists the latest review for each Evaluation and links to review history.
- One Markdown file per review uses a sanitized job title and stable Evaluation ID in its name.
- Evaluation and Generated Document reviews are separate records linked by Evaluation ID.

## Required Review Content

Each review records:

- review type and Evaluation ID
- reviewed input, source snapshots, and exact output
- exact prompt and raw model response
- strategy, model, effort, and generation version
- total duration, stage timings, and input/output sizes when available
- 1-5 scores for factuality, evidence support, job relevance, and usability
- overall verdict, reviewer notes, and review timestamp

The initial Quality Benchmark should contain 3-5 representative Evaluation and Generated Document cases. Additional reviews are optional and preserve history rather than overwriting prior records.
