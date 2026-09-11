# Evaluation latency: speed verdict and speedup plan

Status: proposed

Target repository: jobFinder (`C:\Users\molze\GitHub\jobFinder`, branch `speed` at `07c76df`).
Requested outcome: cut per-Evaluation wall-clock below ~30s while holding review quality at 5/5.
Vault source: `C:\Users\molze\GitHub\Obsidian\AI\docs\quality-reviews\` (index + 3 reviews).

Assumptions: Windows-only; local loopback PostgreSQL; prompt `evaluation.v1` and model
`muse-spark-1.3-contributor-free` stay pinned by default and change only with benchmark
evidence; provider latency variance is out of our control and must be measured, not assumed.

## Executive recommendation

Do not claim the app is getting faster yet. Instrument per-stage timings first (Phase 0),
then ship prompt tool-discipline (Phase 1), then an inline-context `evaluation.v2` variant
(Phase 2) only if still above ~45s, then a model/effort matrix (Phase 3) only if still above
~30s. Reject report caching. Gate every phase on the ADR four-axis rule: latency, tail
latency, automated validity, and human quality — speed alone never wins.

## Scope

In scope: Evaluation-path latency (`start_evaluation` / `retry_evaluation`), prompt wording,
timeout/effort plumbing, stage-timing instrumentation, controlled benchmarking via Quality
Reviews. Out of scope: layout/styling changes, new dependencies, model/provider account
management, automatic updates, report-cache memoization.

## Repository map (facts)

- `C:\Users\molze\GitHub\jobFinder\src-tauri\src\main.rs:260-373` — `execute_evaluation`
  freezes snapshots to `<working>/jobfinder-frozen-<id>`, builds the prompt, and wraps only
  `opencode::run_trusted` in `Instant::now()` → `duration_ms` (`main.rs:294,308`). Snapshot,
  migration, and persist overhead is millisecond-level; ~all of the 76–93s is the model call.
- `C:\Users\molze\GitHub\jobFinder\src-tauri\src\opencode.rs:1064-1174` — `run_inner` spawns
  `opencode run --format json` (`opencode.rs:55-64`), prompt over stdin, with a mandatory
  `--version` compatibility check on every run (`opencode.rs:1122`) and concurrent
  stdout/stderr draining (`opencode.rs:591-592`).
- `C:\Users\molze\GitHub\jobFinder\src-tauri\src\opencode.rs:766-782` — fixed
  `evaluation.v1` prompt. It orders the model to read frozen files but prescribes no tool
  sequence, which is why transcripts show ad-hoc probing.
- `C:\Users\molze\GitHub\jobFinder\src\App.tsx:161-167` — always sends `timeoutMs: null`
  (unbounded run) and no effort parameter. Effort is model-self-reported and persisted at
  `main.rs:352`; the app never requests it.
- `C:\Users\molze\GitHub\jobFinder\src-tauri\src\storage.rs:476-488` and
  `C:\Users\molze\GitHub\jobFinder\src-tauri\src\quality_reviews.rs:850-854` — only total
  `duration_ms` is persisted; stage timings are hardcoded to "unavailable", although the
  benchmark spec (`docs/quality-reviews/README.md:19`) requires them.
- `C:\Users\molze\GitHub\jobFinder\docs\adr\0001-record-quality-benchmarks-in-repository.md:17`
  — speed candidates are judged on latency, tail latency, automated validity, and human
  quality; "the internal meaning of the slower option remains an experiment outcome, not a
  fixed architectural choice."
- `07c76df` (`git show --stat HEAD`) adds only Quality Review provenance (1351-line
  `quality_reviews.rs`, provenance columns, timing wrapper). No speed optimization.

## Vault notes (guidance, not authority)

- `C:\Users\molze\GitHub\Obsidian\AI\docs\quality-reviews\index.md`, section "Generated Quality Review index" — benchmark set is exactly Evaluations 8/9/10, one review each, no Generated Document reviews yet.
- `C:\Users\molze\GitHub\Obsidian\AI\docs\quality-reviews\review-e8-1789124576215-2-who-we-are-looking-for.md`, section "Reviewer notes" — "This evaluation took quite long time, maybe because it was the first after the newer implementation? I.e. no caching yet?" Duration `93528` ms ("Measured duration").
- `C:\Users\molze\GitHub\Obsidian\AI\docs\quality-reviews\review-e9-1789124990980-3-job-description.md`, section "Reviewer notes" — "This time I registered a time of one minute and 20 seconds. Still too slow but quality is on point". Duration `78406` ms. Effort `frozen_single_pass`.
- `C:\Users\molze\GitHub\Obsidian\AI\docs\quality-reviews\review-e10-1789125139225-4-we-are-hiring-an-founding-platform-engineer-to-h.md`, section "Reviewer notes" — "1 minute and 16 seconds. Still too slow but quality is on point". Duration `76197` ms. Effort `low`.
- All three reviews: quality scores 5/5 on all four axes, verdict "Excellent analysis".
- `C:\Users\molze\GitHub\Obsidian\AI\raw\assets\jobFinder-speed-branch-2026-09-11.md`, hero section — "The `speed` branch is `UI` plus exactly one commit … Nothing about layout or speed itself changes. What changes is memory." Confirms no speedup was shipped on this branch.

## Evidence matrix (facts first)

| # | Fact (with citation) | Inference |
|---|---|---|
| 1 | e8: 93,528 ms; e9: 78,406 ms (−16%); e10: 76,197 ms (−3% vs e9). Durations from each review's "Measured duration" line. | Direction is down, but see #2–#5 before claiming improvement. |
| 2 | Each review uses a different posting (posting bytes 6295 / 4434 / 4553; prompt bytes 7494 / 5633 / 5753; stdout bytes 37578 / 42289 / 54400, from each review's "Retained sizes"). | Runs are not comparable; posting length and output size are confounded with time. |
| 3 | e10 has the largest stdout (54,400 B) yet is fastest. | Provider variance dominates input/output size. Size-based explanations are weak. |
| 4 | Effort varies `low` / `frozen_single_pass` / `low` ("Effort" block in each review) while the app never sends effort (`App.tsx:161-167`, persisted at `main.rs:352`). | Effort labels are model self-report, not an app strategy change. e9 is not evidence for a "single-pass" app path. |
| 5 | `speed` branch = `UI` + provenance commit only (`git show --stat HEAD`; vault branch analysis hero section). | The 19% drop is provider noise, not a code effect. |
| 6 | Transcripts show wasted tool roundtrips: e10 does `read(frozen-dir)` → failed `python3` probe (exit 1, "Python was not found") → `Get-Content -TotalCount 200` → full `Get-Content` → ~45s reasoning pause; e9 additionally probes `python --version` / `py --version` and a failing `-Encoding Byte` call (each review's "Raw diagnostics" section). | 5–10s per run is recoverable by prescribing the tool sequence; the remaining ~45s+ generation pause is not. |
| 7 | Every run performs a `--version` check (`opencode.rs:1122`) plus unbounded execution (`timeoutMs: null`). | Fixed per-run overhead plus uncapped tail latency; timeouts would bound the worst case. |
| 8 | Stage timings "unavailable" in all three reviews (`quality_reviews.rs:854` hardcodes this). | Attribution is currently impossible; instrumentation is a prerequisite for any claim. |
| 9 | Host normalization changed outcomes: e8 wire `44/not_recommended` → retained `45/Partial match`; e10 wire `47/not_recommended` → retained `48/Partial match` ("Retained accepted report" vs final text part in "Raw diagnostics"). | Score/recommendation are host-derived (`aggregated_score`, `recommendation_for` at `opencode.rs:830-874`); model wording is not trusted. Benchmarks must compare retained reports, not wire text. |

Preliminary speed verdict: **not proven faster.** The 93.5s → 78.4s → 76.2s sequence is
real timing data but uncontrolled (n=3, different postings, uncontrolled effort, no stage
timings) on a branch with no speed change. Gap to the <30s target is ~2.5×; the observed
trend does not project there.

## Candidate comparison

### A. Prompt tool-discipline (smallest, reversible)

Tighten `evaluation.v1` (`opencode.rs:766-782`): prescribe one `read` of the frozen dir and
one `Get-Content` per snapshot; forbid `python3`/`python` probes and re-reads; include the
failing-transcript excerpts as negative examples. One-file change, no migration.
Effort: hours. Risk: the model may partly ignore it; recovers only tool-roundtrip seconds
(~5–10s, evidence #6), not the generation pause. Reversibility: revert the string.

### B. Inline-context single-pass variant (medium)

New prompt version (e.g. `evaluation.v2`) embedding frozen snapshot bytes in the prompt with
"make zero tool calls, emit JSON only", behind a version flag so `v1` stays comparable.
Touches prompt builder, `main.rs` version plumbing, and tests (`prompt_version` column
already exists). Effort: 1–2 days plus benchmarking. Risk: +9 kB prompt may raise time to
first token; provenance checks in `valid_report` must still pass. Note evidence #4: e9's
`frozen_single_pass` label did not produce a fast run (78s), so this is not a silver bullet.
Reversibility: flag off, `v1` intact.

### C. Model/effort matrix + explicit timeouts (operational)

Add an effort/strategy selector (`App.tsx`, `RunRequest.timeout_ms` at `opencode.rs:79`
already exists but is never set) and benchmark current free-tier model vs. faster/paid model
× 30/60/120s timeouts, ≥5 repeats on the same posting each. Uses existing columns
(`purpose`, `duration_ms`). Effort: days, mostly benchmarking. Risk: quality regression —
gated by the four-axis rule; free-tier latency may be irreducible, which itself is a finding.
Reversibility: config default revert.

### D. Report caching (rejected)

Hash (posting + snapshot bytes + prompt version) → skip the model call on repeats.
Rejected: postings are unique per run so hit rate ≈ 0 (YAGNI); stale-report and
immutability-trigger hazards; most complexity for least gain. Revisit only when repeated
identical evaluations are actually observed. Reviewer caching hypothesis (e8 notes) is
answered by this rejection rationale.

## Chosen design and phased plan

Phase 0 — instrument (prerequisite, ~half day). Retain per-stage timings (prompt-build,
`run_trusted`, normalize, persist) via additive/nullable migration or diagnostics; fix
`quality_reviews.rs:854` so reviews record them. Without this, no <30s claim is verifiable.

Phase 1 — Candidate A. Wording-only prompt change; benchmark same posting × 5 runs
before/after on this machine. Expect 5–10s saving; quality must stay 5/5.

Phase 2 — Candidate B, only if still above ~45s after Phase 1. A/B `v1` vs `v2` on p50/tail
latency + automated validity + human scores.

Phase 3 — Candidate C, only if still above ~30s after Phase 2. Model change needs explicit
sign-off (external cost/credential implications). Timeouts bound tail latency regardless.

Each phase lands as a tracer: instrument → discipline → single-pass variant → model matrix,
each with its own benchmark Quality Reviews (which also grow the benchmark toward the
ADR's 3–5 representative cases and beyond).

## File-level plan

- Phase 0: `src-tauri/src/main.rs` (capture stage spans around `execute_evaluation`),
  `src-tauri/src/storage.rs` (persist them; additive migration in
  `src-tauri/migrations/`), `src-tauri/src/quality_reviews.rs` (render instead of
  "unavailable"), `src/App.test.tsx` + Rust tests (round-trip, preview/confirm shapes).
- Phase 1: `src-tauri/src/opencode.rs:766-782` (prompt text only) + adapter tests.
- Phase 2: `src-tauri/src/opencode.rs` (new prompt builder + version const),
  `src-tauri/src/main.rs` (version plumbing), `src/App.tsx` (display version), tests.
- Phase 3: `src/App.tsx` (effort/timeout selector), `src-tauri/src/main.rs`
  (`validate_timeout` + pass-through), benchmark docs. No prompt-contract break: `v1`
  remains available.

## Test strategy

- Existing gates per README Checks: `npm run typecheck`, `npm test`,
  `cargo check --manifest-path src-tauri/Cargo.toml -j 2`,
  `cargo test --manifest-path src-tauri/Cargo.toml -j 2`.
- New: storage round-trip for stage timings; adapter tests for tightened prompt and `v2`
  zero-tool-call contract; frontend tests for selector/version display.
- Benchmark protocol per candidate: same posting, same snapshots, 5 repeats, record p50 +
  max latency, automated validity (accept/reject rate), and human Quality Review scores.
  Compare retained (host-normalized) reports, not wire text (evidence #9).

## Risks and open questions

- Provider variance (evidence #3) may swamp prompt-level gains; the matrix in Phase 3 is
  designed to surface this rather than assume it away.
- `frozen_single_pass` provenance (evidence #4): confirm whether any app-side experiment
  set effort, or whether it is purely model self-report. Current code reading says the
  latter (`App.tsx:161-167` sends no effort).
- Free-tier model may have an irreducible floor above 30s; if the matrix proves this, the
  honest outcome is a documented floor + timeout/UX mitigation (streaming progress,
  cancellation), not a prompt tweak.
- Rollback: Phase 1 reverts one string; Phase 2 flips the version flag; Phase 3 reverts
  the selector default. DB changes stay forward-only and additive per repo convention.

## Citations

Repository (absolute path + line): `src-tauri/src/main.rs:260-373`, `:294`, `:308`,
`:352`; `src-tauri/src/opencode.rs:55-64`, `:766-782`, `:830-874`, `:1064-1174`, `:1122`;
`src-tauri/src/storage.rs:476-488`; `src-tauri/src/quality_reviews.rs:850-854`;
`src/App.tsx:161-167`; `docs/quality-reviews/README.md:19`;
`docs/adr/0001-record-quality-benchmarks-in-repository.md:17`.
Vault (absolute path + heading): `docs/quality-reviews/index.md` ("Generated Quality
Review index"); `review-e8-…md` ("Run provenance", "Retained sizes", "Reviewer notes",
"Raw diagnostics"); `review-e9-…md` (same sections); `review-e10-…md` (same sections);
`raw/assets/jobFinder-speed-branch-2026-09-11.md` (hero section).
History: `git show --stat HEAD` (`07c76df`), `git log --oneline d9af808..07c76df`.
