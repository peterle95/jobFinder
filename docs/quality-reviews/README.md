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

## Prompt A/B Benchmark

`evaluation.v1` is the control. `evaluation.v2` embeds the frozen snapshot content inline and directs OpenCode to make zero tool calls. For each representative posting, run each version at least five times against the same retained snapshots, then create a Quality Review for every accepted report.

The benchmark summary must record each version's median and maximum `modelRunMs`, accepted/rejected count, and the four human scores from retained host-normalized reports. `evaluation.v2` is the default; retain `evaluation.v1` as the control unless a future benchmark finds a quality or latency regression.

## Model And Timeout Matrix

Leave Model, Effort variant, and Timeout blank for the control. For every candidate model/variant and 30/60/120-second timeout, run the same retained posting and snapshots at least five times and create a Quality Review for every accepted report. Summarize median/max `modelRunMs`, accepted/rejected count, and all four human scores for each cell. Do not adopt a faster cell unless its human scores hold; record a measured latency floor in the issue if none does.
