# Free decision-provider investigation (2026-10-12)

Research report for the Flash-versus-Omni benchmark. No production provider,
scoring, or saved-qualification changes were made. No live calls were run;
the account's Workers Free status is still unverified by a human.

## Approved constraints (12-question interview, all settled)

- **Completely free, no charges.** Daily hard quotas are fine; paid APIs,
  trials, expiring credits, paid fallbacks, and new hardware are out.
- **All 405 Remembered Qualifications stay intact and eligible.** No fixed
  keyword shortlist to buy speed.
- **Accurate EN/DE matching**, preserving React vs React Native and
  experience-level differences.
- **30 seconds end-to-end is a soft target**, not a cancellation deadline.
- **Benchmark first.** First deliverable is this report plus the isolated
  harness; production changes only after review. Hosted Cloudflare first;
  local models deferred.

## Facts (primary sources)

- Workers AI is on Free and Paid plans at $0.011/1,000 Neurons, with a
  **10,000 shared Neurons/day free allocation, reset 00:00 UTC**. Workers
  Free stops at exhaustion; Workers Paid charges overages. Neither
  `@cf/cloudflare/clef` nor `@cf/cloudflare/clef-omni` is in the
  paid-billing-required exception list.
  Source: <https://developers.cloudflare.com/workers-ai/platform/pricing/index.md>
- Native contract is identical across the Clef family: `{state, model,
  questions}`, **1–64 questions/request, 2–255 options/Choice**, structured
  instructions, probabilities summing to one plus confidence. Contexts:
  flash **24,576**, omni **64,000**, clef **65,536** tokens. Input rates:
  flash **3,455**, omni **13,636**, clef **21,818** Neurons/M.
  Sources: <https://developers.cloudflare.com/workers-ai/models/clef-flash/index.md>,
  <https://developers.cloudflare.com/workers-ai/models/clef-omni/index.md>,
  <https://developers.cloudflare.com/workers-ai/models/clef/index.md> and each
  model's `schema-input.json` / `schema-output.json`.
- Confidence is documented only as **"derived from the probabilities"**,
  bounded [0,1]. **No exact formula or cross-model calibration is
  documented.** TypeSafe documents Jev's formula `(pmax−1/n)/(1−1/n)`
  (Source: <https://docs.typesafe.ai/confidence.md>); Run 268's binary
  samples match `(2p−1)²` instead (numerical inference from two samples,
  not a documented contract).
- Run 268 evidence (supplied trace): classification 20,215 input tokens;
  matching 356,642; verification 284,198; composition 957 — **662,012
  aggregate**, not one request. 14 requirements × 23 discovery pages + 3
  career questions each = **364 matching questions**, batched ≤50 and run
  serially (`src-tauri/src/jev.rs:479–554`). Matching + verification ≈
  **96.8%** of tokens. Every statement in a selected group is verified,
  even on weak selection (`src-tauri/src/evaluation.rs:525–565`).
- Scoring for Clef/Laya/local uses `min(reported confidence, selected
  probability)` with ties supplying zero evidence; full/equivalence/
  composition gate **0.70**, positive components **0.50**
  (`src-tauri/src/jev.rs:111–125`,
  `src-tauri/src/evaluation.rs:186–189,573–588`). Observed: p=.8508/c=.4922
  fails both gates; p=.8889/c=.605 passes component only; composition
  p=.7606/c=.2716 cannot promote to full. "Needs confirmation" covers
  partial **and** unknown, so 8/100 does not mean all 14 were missing.
- Cost arithmetic (same-token assumption; tokenizer/batching/retries vary):
  662,012 tokens ≈ flash **2,287**, omni **9,027**, clef **14,444** Neurons.
  Clef cannot fit one fresh daily allowance; omni fits narrowly; any
  omni-plus-flash comparison exceeds the shared day.
- Mistral Small 3.1 offers 128k context and `guided_json` but returns
  **generated text**, needing a new adapter; generated confidence would not
  equal native decision probabilities.
  Source: <https://developers.cloudflare.com/workers-ai/models/mistral-small-3.1-24b-instruct/index.md>
- Desktop Run records carry no usable latency data on the structured path
  (terminal append passes `duration_ms=None`; timing inserts only cover
  local recalculation), so the 30 s target needs fresh measurement.

## Hypotheses (unconfirmed)

1. Shared batch context weakens source binding (ID/position preference over
   semantics).
2. The ID-referencing discovery shape suits Clef poorly vs source-contained
   binary questions.
3. The confidence-scale mismatch withholds correct labels at shared gates.
4. Engine limits persist even after request simplification.

## Experiment design

`scripts/benchmark-clef.mjs` (248 lines, stdlib + fetch, no app imports):

- Fixed **synthetic 405-statement profile** (real records untouched), all
  groups of 18 visited per discovery requirement — no shortlist.
- 4 labelled discovery requirements (DE↔EN paraphrase, React Native
  negative, 5-year vs 1-year level shortfall, DE REST/Datenbanken) plus 6
  binary controls (paraphrase, React≠Native, years, exact, partial,
  absent evidence). Discovery is scored as candidate selection, never as
  points.
- `--variant reference|inline` changes one variable: ID-only criteria vs
  source-text-contained criteria.
- State scoped per request to referenced entries; 4 questions/request;
  200 KB cap; explicit model per run, no auto-fallback; no retries;
  redirects rejected; error bodies withheld; partial results kept with
  `incomplete` status on failure.
- Reports raw choice/probabilities/confidence, correctness, gate outcome
  under the existing conservative policy, token/Neuron estimates (annotated
  as estimates), per-request and total wall time.

## Ranked proposals (decide after benchmark)

1. Source-contained criteria + smaller scoped batches, if `inline` beats
   `reference` on false-meets/missed positives.
2. Provider-specific confidence handling only after measured calibration —
   never blind threshold lowering.
3. Token-aware batching/bounded concurrency only after per-request timing
   shows where time goes.
4. Omni over Flash only if it wins the paired comparison within quota.
5. Never: discarding saved qualifications, replacing confidence with raw
   probability, or claiming a microbenchmark proves full-Run latency.

## Implemented (2026-10-12, user-approved)

All four proposals are implemented, tested, and green:

1. **clef-omni selectable provider** — `DECISION_PROVIDER_CLEF_OMNI` /
   `DECISION_ENDPOINT_CLEF_OMNI` (`setup.rs`), shared Cloudflare token,
   per-endpoint model selector, provider-specific readiness messages,
   `clef-omni` diagnostic slot, Settings option + template + privacy line.
   No auto-fallback; explicit user selection per ADR 0008.
2. **Inline discovery criteria** — `matching()` embeds a 300-char statement
   excerpt in each discovery criterion; full statements stay in state, all
   405 eligible, groups of 18 unchanged, scoring untouched.
3. **Bounded concurrency** — `decide_batched` runs up to 4 batches in flight;
   order-free merge, terminal errors abort the rest and propagate unchanged.
   Split tests use a content-aware mock (`server_dynamic`).
4. **Gate calibration fixture** — `gate_calibration_fixture_…` replays the
   measured b0-type rows through the real report path; changes no threshold.

Verification: `cargo test` 125 passed / 0 failed; `npx vitest run
src/App.test.tsx` 106 passed; `npm run typecheck` clean. (One transient
vitest timing flake in the full `npm test` run passed in isolation and on
re-run.) No live production Run has been made on the new code yet.

## Live result: Flash/reference (run by user, 2026-10-12)

Result file: `$env:TEMP\clef-flash-live.json` — status `complete`, 79/98,
107k input tokens (~370 Neurons, ~4% of daily quota), 25.8 s wall for 25
requests (~1.1 s each).

- Discovery 79/92: finds the right statement when present (m5 TypeScript,
  m0 one-year, m250 REST/DB at conf 0.84). But 13 false picks on
  distractor pages, some high-confidence (React Native lib for a
  TypeScript requirement at conf 0.81; English proficiency offered for a
  5-year requirement). React-vs-Native fails live: React web picked for a
  React Native requirement. Confidence does not separate right from wrong.
- Binary controls 0/6: the model answers `applies` to everything —
  including the absent-evidence control (conf 0.84) and the 1-year vs
  5-year shortfall. Correct-side picks still fail the 0.70 gate on low
  confidence, which explains Run 268's all-confirm outcome.
- Speed: ~1.1 s per serial request extrapolates to ~95 s+ of transport for
  a 364-question Run — the 30 s target needs concurrency, not just fewer
  tokens.
- Caveat found during analysis: the d1 (React Native) gold labels mark the
  m100 page (a statement explicitly about React Native libraries) as
  `unknown`, so both variants "fail" that cell for arguably-correct picks.
  The clean React≠Native cells are d1_memory0 and binary b1.

## Live result: Flash/inline (run by user, 2026-10-12)

Result file: `$env:TEMP\clef-flash-inline.json` — status `complete`, 81/98,
128k input tokens (~441 Neurons), 35.7 s wall. Versus reference (79/98,
107k tokens, 25.8 s):

- Binary choices 6/6 correct (reference: all `applies`, 0/6). With source
  text in the question, the model correctly rejects React≠Native (b1),
  the year shortfall (b2), and absent evidence (b5). But b0/b4 pass choice
  with near-zero confidence (0.009, 0.001) and fail the gate — the
  squared-confidence hazard again. Gate passes: 4/6 vs 0/6.
- Discovery 77/92 vs 79/92: no improvement, same salient-statement false
  picks (m100/m200/m250 on distractor pages). Source binding helps the
  verify step, not the scan step.
- Cost of inline: +19% tokens, +38% wall time for +2 net.

Next: Omni/reference on a later UTC day (paired model comparison).

## Live result: Omni/reference (run by user, 2026-10-12)

Result file: `$env:TEMP\clef-omni-live.json` — status `complete`, 85/98,
107k input tokens (~1,457 Neurons), **7.1 s wall** for the same 25 requests.

- Best score of the three runs (Omni/ref 85, Flash/inline 81, Flash/ref 79).
  Discovery 82/92; binary choices 4/6 with one gate pass (b4). b0 picks
  correctly but misses the 0.70 gate by 0.01 (conf 0.6906, p 0.9155) —
  the gate tragedy in miniature. b5 (absent evidence) still answered
  `applies` at conf 0.60.
- Fastest by far: ~0.3 s/request vs ~1.1 s (Flash/ref) and ~1.4 s
  (Flash/inline). A 364-question workload extrapolates to ~100 s on Omni
  serial — still over 30 s without concurrency, but far closer.
- Costs ~4x Flash per token (~1,457 vs ~370 Neurons for the fixture). A
  full production Run would fit one daily quota (~9,027) with no headroom
  for retries or a second Run; Flash fits ~4 full Runs/day.

## Live result: Omni/inline (run by user, 2026-10-12) — 2×2 complete

Result file: `$env:TEMP\clef-omni-inline.json` — status `complete`, 88/98,
128k input tokens (~1,740 Neurons), 7.3 s wall.

| Run | Score | Discovery | Binary gates | Wall | Neurons |
|---|---|---|---|---|---|
| Flash/reference | 79/98 | 79/92 | 0/6 | 25.8 s | ~370 |
| Flash/inline | 81/98 | 77/92 | 4/6 | 35.7 s | ~441 |
| Omni/reference | 85/98 | 82/92 | 3/6 | 7.1 s | ~1,457 |
| Omni/inline | **88/98** | **84/92** | 4/6 | 7.3 s | ~1,740 |

- Model matters more than variant: Omni beats Flash on both variants;
  inline beats reference on both models. Effects stack.
- Omni/inline binary choices are 5/6 — the only miss is b4, the genuinely
  ambiguous partial case (REST-only evidence for a REST+Postgres
  requirement, answered `unknown` at conf 0.81). b0 again picks correctly
  but fails the gate (conf 0.53 vs p 0.86).
- Discovery plateau at 84/92: remaining misses are salient-statement picks
  (m100/m200/m250) plus React-web-for-Native (d1_memory0) on both models.
  No request shape tested here fixes the scan step.
- Day's total spend: ~3,970 Neurons of 10,000 — within one free quota.

1. Add `clef-omni` as a selectable Decision Engine Provider (own endpoint
   + `clef-omni` slot; no auto-fallback, explicit user selection per ADR 0008).
2. Scope discovery state per request to referenced entries and embed short
   source text in discovery criteria (the inline shape), cutting the ~97%
   token share and the false-pick surface.
3. Run matching batches with bounded concurrency (e.g. 4 in flight) with
   the quota-stop behavior kept — the only path to the 30 s target.
4. Revisit the confidence gate only with a calibration fixture, never by
   blind lowering: b0-type misses (right choice, conf just under 0.70)
   are the measured cost of the current policy.

## Commands (PowerShell, offline first)

```powershell
node scripts/benchmark-clef.mjs --check
node scripts/benchmark-clef.mjs --model clef-flash --variant reference
node scripts/benchmark-clef.mjs --model clef-flash --variant reference > "$env:TEMP\clef-flash-reference.json"
```

Live (only after a human confirms Workers Free with no paid/prepaid path):

```powershell
$env:CLOUDFLARE_ACCOUNT_ID = '<32-hex-account-id>'
$env:CLOUDFLARE_API_TOKEN = '<token-with-workers-ai-read-and-edit>'
node scripts/benchmark-clef.mjs --model clef-flash --variant reference --live --confirm-workers-free > "$env:TEMP\clef-flash-live.json"
```

Suggested order: Flash/reference, then Omni/reference on a later UTC day
(quota), then the `inline` variant — one variable at a time. Save outputs
under `C:\Users\molze\AppData\Local\Temp\opencode` (preferred) or `$env:TEMP`.
This harness cannot exercise the sealed Rust report or full Evaluation Run.
