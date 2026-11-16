# Cover-letter generation algorithm investigation (2026-11-16)

Status: read-only research on branch `algo_v2` at `bc94a5d` ("android fix"). No source file was changed; this note is the only write and is uncommitted. It is written for a planner and an implementor who have not seen the repo.

Feature request, in the owner's words:

> It should be the default mode for generating CVs. Opencode is the alternative and should work. The algorithm should check what the company does and create a tailored cover letter.

Reading conventions used below:

- **[C]** = confirmed by reading the code or by running a command at HEAD.
- **[I]** = inferred; not directly stated by code.
- Citations are `path:line` relative to the repo root `C:\Users\molze\GitHub\jobFinder`.

## 1. Short answer

- **[C]** Today there is exactly **one** wired document-generation backend: **OpenCode** (an external agent CLI). It produces both CVs and cover letters. The UI and the native side both refuse to generate anything unless OpenCode is ready (`src/App.tsx:650-658`, `src-tauri/src/frozen_documents.rs:42-48`).
- **[C]** There is **no generation-mode concept anywhere**: no setting, no request field, no UI selector (`src-tauri/src/setup.rs:20-42`, `src-tauri/src/storage.rs:67-84`, `src/DocumentAuthoring.tsx:106,116`).
- **[C]** A deterministic, offline CV + cover-letter algorithm already exists as `src-tauri/src/documents.rs` (1576 lines, 14 unit tests), added by the HEAD commit. It is an **orphan file**: `src-tauri/src/main.rs:3-18` has no `mod documents;`, so it is not compiled, not tested, and not reachable. ADR 0009 describes it as already having *replaced* OpenCode; the code does not match the ADR.
- **[C]** That algorithm's cover letter is a fixed English template that inserts the **company name and role title only** (`src-tauri/src/documents.rs:1074-1110`). Nothing in the app knows or checks what a company does.
- **[I]** Most plausible mapping of the owner's sentence: (a) wire the built-in algorithm as the **default** way to generate documents (CV and cover letter), (b) keep **OpenCode as a selectable, working alternative** instead of removing it as ADR 0009 says, and (c) extend the cover-letter part so it reflects **what the company does**. Part (c) has no existing support and needs product decisions (section 10).
- The launching agent's guess ("an existing pipeline with multiple backends, in-app algorithm and OpenCode") is **half right**: both backends exist as code, but only OpenCode is wired, and there is no selection mechanism to extend. The selection mechanism has to be built.

## 2. What the product is

- **[C]** jobFinder "evaluates manually entered job postings against user-selected, read-only career materials" and "stores local evaluation history and optionally generated Markdown application documents" (`CONTEXT.md`, opening paragraph).
- **[C]** Stack: Tauri 2 desktop app. Rust backend in `src-tauri/` (sqlx 0.8 + PostgreSQL, tokio, reqwest 0.12, keyring 3, rusqlite 0.32; `src-tauri/Cargo.toml`). React 19 + TypeScript + Vite 7 frontend in `src/` (`package.json`).
- **[C]** Platform: Windows only. Bundle target is `["nsis"]` in `src-tauri/tauri.conf.json`; `src-tauri/gen/` contains only `schemas/`. There is **no Android project** despite the HEAD commit title "android fix".
- **[C]** The webview CSP is `connect-src ipc: http://ipc.localhost` (`src-tauri/tauri.conf.json`), so the frontend cannot make outbound web requests. All network I/O must be native Rust.
- **[C]** Storage: PostgreSQL, 10 migrations in `src-tauri/migrations/`. Without Postgres the app runs "session only" in memory (`src-tauri/src/command_store.rs`); saved Generated Documents require Postgres (`README.md:45`).
- **[C]** Run/build (`README.md:7-26`, `package.json` scripts): `npm run dev` (= `tauri dev`), `npm run dev:web` (browser preview at `http://127.0.0.1:1420`, native calls disabled), `npm run tauri -- build --debug --no-bundle`. Prerequisites: Node 22.12+, Rust stable MSVC, VS C++ Build Tools, WebView2, PowerShell 7 for smoke scripts.

### Domain vocabulary (use these terms; `CONTEXT.md`)

| Term | Meaning |
| --- | --- |
| Evaluation | One posting assessed against frozen Career Materials; has a lifecycle and an accepted report. |
| Run | One recorded execution with provenance (`purpose` is `evaluation` or `document_generation`). |
| Generated Document | "An editable, single-column Markdown CV or cover letter produced for an Evaluation from its accepted report and frozen snapshots, foregrounding evidence for high-weight criteria without inventing facts." (`CONTEXT.md:16`) |
| Criterion / Evidence | A weighted requirement and "a traceable local-source excerpt or linked web source that supports a Criterion" (`CONTEXT.md:24`). |
| Career Materials | User-selected read-only files; snapshotted ("frozen") per Evaluation. |
| Decision Engine Provider | Hosted or local service that answers typed multiple-choice questions for Evaluations. Not a text generator. |
| Confirmation, Remembered Qualification | User corrections to criteria, optionally remembered. |

Agent docs: `AGENTS.md`, `docs/agents/issue-tracker.md` (GitHub Issues via `gh`), `docs/agents/triage-labels.md`, `docs/agents/domain.md`. Rule that matters here: "If a change contradicts an existing ADR, call that out explicitly rather than silently overriding it" (`docs/agents/domain.md:22`).

## 3. How document generation works today (end to end)

All **[C]**.

1. **UI trigger.** `src/DocumentAuthoring.tsx` exports the hook `useDocumentAuthoring`. Kinds are `'cv' | 'cover_letter'` (line 6). Buttons "Generate CV", "Generate cover letter", "Generate both" (lines 215-218); in the direct origin they read "Generate tailored ...".
2. **Two origins** (line 38):
   - `saved`: the posting equals an accepted, Postgres-backed Evaluation. Calls `invoke('generate_documents', { request: { evaluationId, kinds, replaceExisting } })` (line 106).
   - `direct`: any pasted posting without an Evaluation. Calls `invoke('generate_documents_direct', { request: { posting, paths, kinds } })` (line 116). Results are ephemeral drafts.
   - Neither payload carries a company, role, or backend/mode field. Exact payload shapes are asserted in `src/DocumentAuthoring.test.tsx:221,232,451`.
3. **Gates.** `src/App.tsx:650` computes `opencodeReady` from the diagnostics list; `documentGate` (653-654) and `directGate` (655-658) disable the buttons with "Connect OpenCode to generate documents" / "Connect OpenCode to tailor documents". The status pill reads "History on • OpenCode connected" or "Connect OpenCode" (`src/App.tsx:110`).
4. **Native commands.** `src-tauri/src/main.rs:352` `generate_documents` and `:412` `generate_documents_direct`, both registered at `main.rs:534-535`. The saved path: `frozen_documents::check_readiness()` → reject session-only ids → `storage::validate_generate_documents_request` → require accepted report and `report_run_id` → `document_exists` unless `replace_existing` → `frozen_documents::execute(...)` → `storage::persist_generation(...)`. The direct path snapshots sources, runs `execute` with `Origin::Direct`, and returns the documents without persisting.
5. **The single backend.** `src-tauri/src/frozen_documents.rs` (138 lines):
   - `check_readiness()` (42-48) fails with `opencode_unavailable` unless `opencode::diagnostic().await.status == "ready"`.
   - `execute(config, origin, kinds, operation)` (52-122) writes each frozen snapshot to `snapshot-{position}.bin` in a temp directory under the configured working directory (`materialize`, 124+), builds a prompt with `opencode::documents_prompt` (saved) or `opencode::documents_prompt_direct` (direct) (lines 70-71), calls `opencode::run_trusted(config, &prompt, None, ...)` (line 76; `None` = no timeout), linearizes cancellation with `operation.begin_acceptance()`, cleans up, validates, and returns a `storage::GenerationAttempt`.
6. **Persistence.** `src-tauri/src/storage.rs:858-884` `persist_generation` → `persist_generated_documents` (905-995): one transaction that re-checks the Evaluation is still `accepted` with the same report, inserts a Run with purpose `document_generation`, and upserts into `generated_documents` (`ON CONFLICT (evaluation_id, kind) DO UPDATE`). Failed, cancelled, stale and cleanup-failed attempts are recorded as terminal Runs (`persist_generation_outcome`, 886-903). This is ADR 0003.
7. **Table.** `src-tauri/migrations/202609090002_generated_documents.sql`: `generated_documents(id, evaluation_id, kind CHECK IN ('cv','cover_letter'), generated_content, content, created_at, updated_at, UNIQUE(evaluation_id, kind))`. `202609300008_truthful_cvs.sql` adds the trigger rule "replacement requires a completed generation run" (a `generated_content` change needs a new `generation_run_id` pointing at a completed `document_generation` Run).
8. **Editing and export.** Textarea per document with live `DocumentPreview`; `save()` (`DocumentAuthoring.tsx:167-185`) → `save_generated_document` (only `content` is updated, `storage.rs:997-1023`); `copy()` (187-194); `print()` (196-207) calls `window.print()` and the user picks "Microsoft Print to PDF". There is no file export other than print (`README.md:49-51`).

### Modes and backends: where they are (not) defined

| Place | What exists | Citation |
| --- | --- | --- |
| Config file | No document-mode field. Fields: `schemaVersion`, `repository`, `workingDirectory`, `careerMaterialPaths`, `db*`, `decisionProvider`, `decisionEndpoint`, `communityConsentEndpoint`. Struct is `deny_unknown_fields`. | `src-tauri/src/setup.rs:20-42` |
| Request structs | `GenerateDocumentsRequest { evaluation_id, kinds, replace_existing }`, `DirectDocumentsRequest { posting, paths, kinds }`, both `deny_unknown_fields`. | `src-tauri/src/storage.rs:67-84` |
| Settings UI | Only a "Decision engine" fieldset (Provider select, endpoint, key) and a readiness row labelled OpenCode. | `src/App.tsx:478-506`, `:546` |
| Run provenance | Hardcoded to OpenCode: `prompt_version: opencode::DOCUMENTS_PROMPT_VERSION`, `provider: "opencode"`, `endpoint: "unknown"`. | `src-tauri/src/storage.rs:846-854` |
| Attempt struct | `GenerationAttempt` has `prompt, model, effort, diagnostics, duration_ms, stage_timings` but **no** provider / endpoint / prompt-version fields. | `src-tauri/src/storage.rs:106-116` |

Consequence **[I]**: adding a second backend means adding (1) a selection input, (2) provenance fields on `GenerationAttempt` or a parameter to `generation_request`, (3) a per-mode readiness gate in both `App.tsx` and `frozen_documents.rs`, and (4) error copy that is not OpenCode-specific (`DocumentAuthoring.tsx:23,128,143,212`).

## 4. OpenCode integration

All **[C]**, `src-tauri/src/opencode.rs` (2473 lines).

- **Invocation.** `opencode run --format json [--model provider/model]`, cwd = working directory, prompt written to stdin (404-422, 857-869). No shell; `.cmd`/`.bat` wrappers are not executed (923-936, `README.md:245`).
- **Discovery.** `JOBFINDER_OPENCODE_PATH` → PATH → npm bins → `where.exe` (963-998). Version check accepts any non-empty `--version` (comment at 1037-1039). ADR 0002's "pinned 1.18.30 fail-closed" is **not** in the code.
- **Model.** `JOBFINDER_OPENCODE_MODEL` → OpenCode's own config file → last-used model read from OpenCode's SQLite database via `rusqlite` (54-72, 193, 286-328, 392-402). jobFinder never configures OpenCode's provider or key.
- **Inputs.** Posting text, a compact report summary (score, recommendation, strengths, criteria title/weight/status/rationale/qualification; 1140-1159), and paths to the materialized frozen snapshot files. Limit `MAX_PROMPT_BYTES` = 1 MiB (20).
- **Prompts.** Inline Rust strings: `documents_prompt_direct` (1099-1126) and `documents_prompt` (1133-1185); version constant `DOCUMENTS_PROMPT_VERSION = "documents.v2"` (17). Grounding rules: "Use only the frozen files listed below; they are read-only. Do not write, edit, rename, or create any files. ... never invent employers, dates, metrics, skills, or tools." Cover-letter instruction: "Cover letter: concise, motivation plus the top 2-3 strengths; at most one gap may be acknowledged honestly." **Neither prompt passes a company or role, asks what the company does, or permits web research.**
- **Outputs.** JSON-lines event stream validated by `ContractState` (566-703); final payload must contain `contractVersion jobfinder.run.v1`, `resolvedModel`, `effort`, and `documents: [{kind, content}]`. `valid_documents` (705-718): 1-2 documents, kinds `cv` or `cover_letter`, non-empty, at most 1 MiB, unique. **OpenCode does handle cover letters.**
- **Failure handling.** Outcome precedence in `finish` (1445-1497): `cancelled` → `timed_out` → `process_failed` → `io_failed` → `diagnostics_overflow` → contract failure (`provider_error`, `incompatible_output`, `malformed_output`) → `incomplete_output` → `completed`. `frozen_documents.rs` maps these to `cancelled`, `opencode_unavailable`, `provider_error`, `invalid`, `cleanup_failed` and records each as a terminal Run on the saved path.
- **Cancellation.** `tokio::sync::watch` channel owned by `ActiveOperations` (`src-tauri/src/active_operation.rs:24-47`); only one operation may be active (`conflict` otherwise, line 27-31); the process tree is killed with `taskkill /T /F` (`opencode.rs:781-795`); `begin_acceptance` (`active_operation.rs:56-64`) makes a cancellation acknowledged before acceptance win over late valid output. UI: `cancel()` → `cancel_active_evaluation` (`DocumentAuthoring.tsx:159-165`).
- **Diagnostics.** `diagnostic()` (1047-1093) returns id `"opencode"` with status `missing` / `ready` / `invalid` / `unavailable`.
- **Test seam.** `JOBFINDER_FAKE_OPENCODE` = `success` | `failure` | `incomplete` | `late` | `missing` (1049, 1324-1369, `fake_output` 1187-1222).
- **Coupling to note.** `src-tauri/src/jev.rs:3` and `src-tauri/src/active_operation.rs:2,66` import `opencode::{RunOutput, ...}`, so Evaluation code depends on types defined in `opencode.rs`. The orphan `src-tauri/src/run_protocol.rs` (72 lines) is a drafted home for those types; it is not wired either.

"Should work" **[I]**: OpenCode works today at HEAD (it is the only path, and its tests pass). The risk is regression when the default changes: every OpenCode gate, error message and test currently assumes OpenCode is the only way.

## 5. Branch `algo_v2` versus `main`

**[C]** `git log main..algo_v2` = 31 commits; `git diff main...algo_v2 --stat` = 34 files, +7143/−1452. `main` tip is `02b8e12 opencode fix`.

What the branch changes, grouped:

- **Authoring consolidation (wired, tested):** `src/DocumentAuthoring.tsx` (+243) and its test (+537), `src-tauri/src/frozen_documents.rs` (+138), `src-tauri/src/active_operation.rs` (+88), `src-tauri/src/evaluation_run.rs` (+106), `src-tauri/src/operation_tests.rs` (+1849), `CvPreview` renamed to `DocumentPreview`. Tracked by closed issues #60-#70 (spec #60 "deepen authoring, Run lifecycle, Provider policy and generation").
- **Provider policy (wired, tested):** `src-tauri/src/provider.rs` (+344), Gemini as default Provider (ADR 0010), `secrets.rs`, `setup.rs`.
- **Deterministic documents (NOT wired):** `src-tauri/src/documents.rs` (+1576), `src-tauri/src/run_protocol.rs` (+72), ADR 0009. The HEAD commit added these but did not touch `main.rs`, `frozen_documents.rs`, `opencode.rs`, `storage.rs` or `Cargo.toml`.

### The existing algorithm whose shape a cover-letter algorithm should mirror

**[C]** `src-tauri/src/documents.rs`:

```rust
pub(crate) struct Request<'a> {          // :21
    pub posting: &'a str,
    pub report: Option<&'a Value>,       // Some = saved origin, None = direct origin
    pub snapshots: &'a [(&'a str, &'a [u8])],
    pub kinds: &'a [String],
    pub company: Option<&'a str>,        // :26
    pub role: Option<&'a str>,           // :27
}
pub(crate) struct Output { pub documents: Vec<GeneratedDocumentInput>, pub coverage: Coverage, pub prompt: String }  // :30
pub(crate) fn compose(request: &Request<'_>) -> Result<Output, StorageError>   // :59
```

- Provenance constants (12-17): `PROMPT_VERSION = "documents.algorithm.v1"`, `CONTRACT_VERSION = "jobfinder.run.v1"`, `MODEL = "jobfinder.algorithm"`, `EFFORT = "deterministic"`, `PROVIDER = "local"`, `ENDPOINT = "local"`.
- Primary CV = the **first** Career Materials file; must be `.md`/`.markdown`/`.txt`, UTF-8, and detected as English (108-131). Errors: `primary_cv_missing`, `primary_cv_unsupported`, `primary_cv_encoding`, `primary_cv_not_english`, `invalid_report`, `no_requirements`, `no_supported_requirements`. **None of these codes is handled in `DocumentAuthoring.tsx:124-145`**, so they would fall through to the generic "could not be generated" message.
- Method: requirements come from the accepted report (saved) or from the posting (direct); IDF-weighted lexical matching against CV bullets; `COVERAGE_THRESHOLD = 0.2` (19); CV lines are selected and reordered verbatim (`compose_cv`, 847-995). Module header (1-5): "no requirement text, paraphrase, translation, or new fact enters a document."
- Cover letter (`compose_cover_letter`, 1074-1110): "Dear Hiring Team," → one opening sentence built from role/company (1082-1087; four variants down to "I am applying for the advertised position.") → "My experience includes:" + up to three verbatim top CV bullets (`top_bullets`, 1112-1146) or the CV summary → "Thank you for considering my application." → "Kind regards,\n{name}".
- `Coverage` (38-57) reports per requirement which CV lines were used. No UI renders it today.
- `build_prompt` (1195-1234) serialises a JSON provenance record including `company` and `role`.
- 14 inline tests (from 1333), for example the letter assertions at 1410-1414 and the neutral-opening test at 1456-1472. **They have never run**, because the file is not in the module tree. Whether the file compiles against current `storage.rs` types is unverified **[I]**; its only crate import is `crate::storage::{GeneratedDocumentInput, StorageError}` (line 7), both of which exist (`storage.rs:23-27`, `98-103`), so the risk is low.

### ADR 0009 versus the code (must be called out, per `docs/agents/domain.md:22`)

| ADR 0009 says | Code at HEAD |
| --- | --- |
| Deterministic generation "replaces OpenCode" | OpenCode is the only wired path (`frozen_documents.rs:42-76`). |
| `opencode.rs`, readiness/version/model discovery, prompt contracts, `JOBFINDER_OPENCODE_*` seams, `rusqlite`, temp-file materialisation "are removed" | All present (`opencode.rs`, `Cargo.toml:23`, `frozen_documents.rs:124+`). |
| "The document panel prefills [company and role] from the posting and requires confirmation" | No such inputs in `DocumentAuthoring.tsx`; no extraction code. |
| Provenance `provider=local`, `endpoint=local` | `storage.rs:846-854` hardcodes `opencode` / `unknown`. |

The owner's sentence ("Opencode is the alternative and should work") **contradicts ADR 0009's removal of OpenCode**. The plan should include amending ADR 0009 (or adding ADR 0011) to say: algorithm is the default, OpenCode is a selectable alternative.

## 6. What the app knows about a company today

All **[C]** unless marked.

- **Nothing is stored.** An `Evaluation` has `id, posting, lifecycle, accepted_report, report_run_id, created_at, snapshots, runs, documents` (`storage.rs:161-173`): no company, role or title column. The history "title" is just the first line of the posting, cut to 240 characters (`storage.rs:1142`).
- **The report has no company field.** `Report { score, recommendation, criteria, strengths, gaps, uncertainty, conflicts, actions, sources }` with `deny_unknown_fields` (`src-tauri/src/evaluation.rs:13-25`).
- **The posting is free text.** One textarea; no structured fields, no URL field.
- **Company text is recognised only to be thrown away.** `src-tauri/src/evaluation/filter.rs`: `context_heading` (27-38) matches "about us", "about the company", "who we are", "company overview", "über uns", "unser unternehmen"; `exclusion` (80-137) drops those segments with reasons such as "Company, benefits, or application section; no explicit candidate requirement." (125) and "Employer background or benefits, not a candidate qualification." (134; phrases "we offer", "our company", "our mission", "we are a", "wir sind ein", "unsere mission"). The dropped items stay in the `FilterReport { algorithm, truncated, items: [{ requirement, included, reason }] }` with their text. The Decision Engine classification also has a `context` choice: "Company, benefits, or role background, not a candidate requirement." (`evaluation.rs:474-482`).
- **No web capability.** The only outbound HTTP in the native app is the POST to the selected Decision Engine endpoint (`src-tauri/src/jev.rs:202-384`). There is no fetch, search, scraping, or URL handling. The frontend cannot fetch (CSP).
- **Decision Engine Providers cannot write prose.** The wire format is choice-only: `Question { kind: "choice", ... }`, `Answer { choice, probabilities, confidence }` (`jev.rs:59-101`), enforced by `validate` (103-142). README: "Providers make structured fit decisions; they never write report prose, scores, or evidence excerpts." (`README.md:97`).
- **The schema anticipates external sources but nothing produces them.** `Evidence { kind: Local|External, source, excerpt, url }` and `ReportSource { title, url }` exist (`evaluation.rs:85-106`); the built report always sets `"sources": []` (`evaluation.rs:705`).
- **Algorithm stop-words** include "role", "position", "company", "companies" (`documents.rs:823-824`), so company words are deliberately ignored in matching.

### Capabilities that could feed "check what the company does"

| Capability | Exists? | Notes |
| --- | --- | --- |
| "About us" text inside the pasted posting | Partly: recognised by `filter.rs` (English/German headings and phrases), currently discarded | Offline, deterministic, already frozen with the Evaluation. No extraction of a company name or summary exists. Only available when the posting includes such a section. |
| Company name / role title | No: no extraction, no field, no UI | `documents.rs` accepts them as inputs; ADR 0009 expects UI prefill + confirmation. |
| User-entered company description | No | Would need a UI field and a request field. |
| Native web fetch of a company site | No | `reqwest` is already a dependency; needs URL input, safety rules (compare `provider::is_safe_decision_endpoint`), a privacy decision, and it breaks ADR 0009's "offline". |
| Web search | No | No search provider, no key handling for one. |
| Generative LLM summarising the company | No | Decision Engine Providers are choice-only. A new generative call would be a new Career-Materials/posting recipient, which ADR 0008 treats as "a user-visible privacy decision". |
| OpenCode doing the research | Possible in principle **[I]** | OpenCode is an agent CLI that may have web tools depending on the user's own OpenCode configuration; today's prompt restricts it to the frozen files and jobFinder does not control its tools. |

What is missing for every option: a place to **store** company information with the Evaluation (so a Generated Document stays reproducible from "its accepted report and frozen snapshots"), a way to **show the user what was found**, and a rule for **what wording may enter the letter** (section 10).

## 7. LLM usage

All **[C]**.

- **Evaluations:** Decision Engine Providers, manually selected, no automatic fallback (ADR 0008). `src-tauri/src/provider.rs` owns identity, consent, credentials and the wire kind (`SystemOne`, `Cloudflare(model)`, `Gemini`). Providers: Gemini `gemini-decision-1` (default for new installs, endpoint `https://generativelanguage.googleapis.com/v1beta/decisions`, header `x-goog-api-key`; ADR 0010), Jev (`https://api.typesafe.ai/v1/systemone`, bearer), Clef flash/omni (Cloudflare Workers AI), Laya (community endpoint with explicit consent), local llama.cpp sidecar (`docs/local-sidecar.md`).
- **Client:** `src-tauri/src/jev.rs` `send(client, provider, endpoint, key, batch, patient)` (202-384) with status mapping (401 `invalid_key`, 402 `payment_required`, 413 `request_overflow`, 422 `invalid_request`, 429/529 backoff or `quota_exhausted`), 2 MiB request/response caps (31-32), Gemini request budget 64 KiB and long patient timeout (39-47), response redaction.
- **Prompts** are inline Rust strings: Evaluation instructions in `src-tauri/src/evaluation.rs` (`PROMPT_VERSION = "evaluation.jev.v5"`, line 9; batches built at 474-651); document prompts in `src-tauri/src/opencode.rs:1099-1185`. There is no prompt directory or template files.
- **Documents:** OpenCode with whatever model the user's OpenCode installation uses; jobFinder holds no key for it.
- **Keys:** OS credential manager via `keyring` (`src-tauri/src/secrets.rs`; "Secrets never cross the read-config IPC boundary or enter config.json."). Env imports `JEV_API`, `CLEF_API`, `GEMINI_API`. `.env` is **not** auto-loaded (`.env.example`); a real `.env` exists at the repo root and is git-ignored (`.gitignore:7`). It was not read for this note.
- **Config:** `config.json` handled by `src-tauri/src/setup.rs` (`Config`, 20-42; validation 154-213; schema versions 1 and 2 accepted, 240; defaults 269-281; v1→v2 migration 331, 400-404).

## 8. Implementor environment

### Commands (verified at HEAD on 2026-11-16 unless noted)

| Check | Command | Result at HEAD |
| --- | --- | --- |
| Typecheck | `npm run typecheck` (`tsc --noEmit`) | **[C]** passes |
| Frontend tests | `npm test` (= `vitest run && npm run prototype:check`); vitest alone: `npx vitest run` | **[C]** vitest: 3 files, 166 tests pass, about 47 s. `prototype:check` not run. |
| Rust tests | `cargo test --manifest-path src-tauri/Cargo.toml -j 2` | **[C]** 186 passed, 0 failed, 6 ignored; build about 1 m 40 s, tests 12 s |
| Rust check | `cargo check --manifest-path src-tauri/Cargo.toml -j 2` | not run separately |
| Credential store | `cargo test --manifest-path src-tauri/Cargo.toml --test credential_store -- --ignored` | not run (touches the real OS credential store) |
| Debug build | `npm run tauri -- build --debug --no-bundle` | not run |
| Desktop smoke | `npm run desktop:smoke` (`scripts/desktop-smoke.ps1`, needs `pwsh`) | not run; it sets `JOBFINDER_OPENCODE_PATH` to a non-existent exe (`scripts/desktop-smoke.ps1:38`), i.e. it exercises the **OpenCode-missing** state and does not generate documents |
| Release smoke | `npm run release:smoke` | not run |
| PDF regression | `python scripts/check-cv-pdf.py --browser "C:\Program Files\Google\Chrome\Application\chrome.exe"` (Chrome + `pypdf`) | not run; asserts A4 and a **one-page cover letter** (`README.md:53`) |
| Design check | `npm run design:check` | not run |

Source: `README.md:254-262`, `package.json`.

### Test layout

- Frontend: vitest + jsdom + Testing Library, `src/**/*.test.tsx` (`vite.config.ts`). `invoke` is mocked with `vi.mock('@tauri-apps/api/core')` (`src/DocumentAuthoring.test.tsx:7`). Files: `src/App.test.tsx`, `src/DocumentAuthoring.test.tsx`, `src/DocumentPreview.test.tsx`.
- Rust: inline `#[cfg(test)]` modules plus `src-tauri/src/operation_tests.rs`, `session_tests.rs`, `setup/tests.rs`, and `src-tauri/tests/credential_store.rs`. Command-level tests use `tauri::test::mock_builder()` and `get_ipc_response` (`main.rs:550+`; document command cases around `main.rs:966-1089`).
- Seams: `JOBFINDER_FAKE_OPENCODE`, `JOBFINDER_FAKE_JEV`, `JOBFINDER_TEST_DATABASE_URL` (Postgres-backed tests run only when set; `README.md:284`), `JOBFINDER_OPENCODE_PATH`, `JOBFINDER_OPENCODE_MODEL`.

### CI

**[C]** One workflow, `.github/workflows/release.yml`, triggered only by a `v*` tag push: `npm ci`, `npm test`, `cargo test -j 2`, version consistency check, signed NSIS build, GitHub release. **No CI on branches or pull requests**, no typecheck step, no lint step.

### Gaps and things that make verification hard

- **No lint or format tooling.** No eslint, prettier, `rustfmt.toml`, `clippy.toml` or `.editorconfig`. Match the surrounding style by hand (the Rust code uses long lines and dense one-liners; the TSX likewise).
- **No coding-standards document.** The closest are `AGENTS.md`, `docs/agents/*.md`, `CONTEXT.md` and the ADRs. No dev log.
- **Orphan code is invisible to the compiler.** `documents.rs` and `run_protocol.rs` produce no errors, warnings or test results until a `mod` line is added. Expect dead-code warnings and possibly compile fixes on first wiring.
- **Tests encode "OpenCode is the only backend".** `src/App.test.tsx` mentions OpenCode 66 times, for example the gate title assertions at `:762` and `:2034`, the status pill at `:2020`, `:2157`, `:2209`, `:2260`, `:2528`, the default diagnostics fixtures at `:13`, `:268`, `:2633`, and three "recovers document generation after a transient OpenCode outage" tests. `src/DocumentAuthoring.test.tsx:137-164` asserts OpenCode-specific error copy. `session_tests.rs` expects diagnostics ids `["gemini", "postgres", "opencode"]`. A default-mode change will touch many of these.
- **Strict payloads.** `deny_unknown_fields` on `Config` and both request structs means UI and native changes must land together, and a new `config.json` field needs `#[serde(default)]` (older builds would reject the file; decide whether to bump `schemaVersion`, currently 2).
- **Postgres-dependent paths** (saved Generated Documents, provenance) are only tested when `JOBFINDER_TEST_DATABASE_URL` is supplied; without it the saved-origin persistence of a new mode is not exercised by `cargo test`.
- **No end-to-end document smoke.** Real generation is only reachable by running the desktop app with OpenCode installed, or with `JOBFINDER_FAKE_OPENCODE=success`. A deterministic algorithm mode would be the first backend that can be tested end to end without fakes.
- **Print/PDF is manual** apart from `scripts/check-cv-pdf.py`, which uses fixtures and not generated output.
- **Doc drift.** `README.md:45-55,97,152,245` describes OpenCode as the document writer; ADR 0009 says it is removed; ADR 0002 mentions a version pin that is not in code.

## 9. Conventions for notes, plans and specs

- **[C]** Research notes: dated Markdown at the `docs/` root, named `<topic>-investigation-<YYYY-MM-DD>.md` (existing: `docs/clef-free-provider-investigation-2026-10-12.md`, `docs/remembered-qualification-recall-audit-2026-10-03.md`). There is no `docs/research/` or `docs/plans/`. This note follows that convention.
- **[C]** Decisions: `docs/adr/NNNN-title.md` (0001-0010 exist; next is 0011).
- **[C]** Specs and work items: GitHub Issues via `gh` (`docs/agents/issue-tracker.md`), a "Spec: ..." parent issue with numbered child slices labelled `ready-for-agent` (examples: #46 with #47-#58, #60 with #61-#70). All 70 issues are closed; none covers this feature.
- **[C]** Glossary changes go in root `CONTEXT.md`.

## 10. Open questions for the owner

Each question lists realistic options and the one the existing code leans toward.

**Q1. What does "default mode" cover: all documents or only cover letters?**
- (a) The built-in algorithm becomes the default for both CVs and cover letters; OpenCode is the alternative for both.
- (b) Only cover letters use the new algorithm; CVs stay on OpenCode.
- (c) Only CVs (the literal wording), cover letters stay on OpenCode but get company tailoring.
- Code leans to **(a)**: `documents.rs` and ADR 0009 treat both kinds as one deterministic generation, and one Run records both kinds.

**Q2. How is the alternative chosen?**
- (a) A saved choice in Settings (like the Decision-engine Provider selector).
- (b) A choice next to the Generate buttons each time.
- (c) Automatic: use OpenCode only when the algorithm cannot produce a result, or the reverse.
- Code leans to **(a)**; ADR 0008 explicitly rejects automatic fallback for Providers because the recipient of Career Materials is a privacy decision, and switching to OpenCode sends materials to whatever model OpenCode uses.

**Q3. Where does the information about "what the company does" come from?**
- (a) Only from the pasted posting (its "About us" / company section). Offline, nothing leaves the device, but empty when the posting has no such section.
- (b) The user types or pastes a short company description (optionally prefilled from the posting).
- (c) jobFinder looks the company up on the web (user supplies or confirms a company website; the app fetches it).
- (d) OpenCode does the research when OpenCode mode is selected; the built-in mode uses (a) or (b).
- (e) A new AI call summarises the company.
- Code leans to **(a) with (b) as confirmation**: the posting filter already recognises company sections, ADR 0009 requires offline, deterministic generation, and the app has no web or text-generating capability. (c) and (e) are new capabilities with privacy implications.

**Q4. How may the letter talk about the company?**
- (a) Fixed sentence patterns that insert confirmed facts (company name, role, maybe a short "what the company does" phrase the user confirmed).
- (b) Quote or lightly reuse the company's own wording from the posting.
- (c) Freely written sentences connecting the candidate's experience to the company (needs a text-generating model).
- Code leans to **(a)**: ADR 0009 says "Requirement text is never copied into a document, wording is never paraphrased or translated", and the only wording source is the Primary CV. (b) and (c) require changing that rule.

**Q5. Must the user confirm company and role before generating?**
- (a) Yes: prefilled from the posting, editable, required for cover letters.
- (b) Optional: prefilled, generation proceeds with neutral wording if left empty.
- (c) No inputs; fully automatic.
- Code leans to **(a)** for the UI (ADR 0009) with (b)'s neutral wording kept as the fallback in the algorithm.

**Q6. Which language should the letter be in, and how long?**
- Language: (a) English only; (b) follow the posting's language (German postings are already parsed); (c) user choice.
- Length: (a) one A4 page, short template (current); (b) longer, several paragraphs.
- Code leans to **English only** (the algorithm rejects non-English CVs with "jobFinder does not translate documents") and **one page** (the PDF check asserts a single-page cover letter).

**Q7. Should the built-in mode work without OpenCode, without a saved Evaluation, and without Postgres?**
- (a) Yes to all: built-in generation needs only a posting and an English Primary CV; saving still needs Postgres.
- (b) Only for saved, accepted Evaluations.
- Code leans to **(a)**: the algorithm accepts a posting without a report, and unsaved "tailored" drafts exist today.

**Q8. Should company information be remembered?**
- (a) Stored with the Evaluation so the letter can be regenerated identically and shown in history.
- (b) Used once and kept only inside the generation record.
- (c) Remembered across postings for the same company.
- Code leans to **(b)** today (the algorithm writes company and role into the Run's provenance record only); (a) needs a database change.

**Q9. Should the user see why the letter says what it says?**
- (a) Show which CV lines and which company facts were used (the algorithm already computes a coverage list that no screen shows).
- (b) No explanation, just the letter.
- Code leans to **(a)** being cheap, but nothing displays it yet.

**Q10. Should the earlier decision "the algorithm replaces OpenCode" be formally reversed?**
- (a) Yes: record that the algorithm is the default and OpenCode remains a supported alternative.
- (b) No: keep the plan to remove OpenCode later and treat it as temporary.
- The owner's sentence implies **(a)**; ADR 0009 currently says the opposite.

## 11. Suggested shape for the planner (inferred, not decided)

**[I]** throughout.

1. Wire `documents.rs` (`mod documents;`), get its 14 tests compiling and passing, without changing behaviour.
2. Introduce a document-generation mode (name it in `CONTEXT.md`): `algorithm` (default) and `opencode`. Likely homes: a `#[serde(default)]` field on `Config` (`setup.rs:20-42`) surfaced in Settings next to the Decision-engine fieldset (`App.tsx:478+`).
3. Branch in `frozen_documents.rs`: `check_readiness` and `execute` per mode; the algorithm path needs no temp-file materialisation and no process, but should still honour `Operation` exclusion and return a `GenerationAttempt`.
4. Parameterise provenance: `storage.rs:846-854` must record `local`/`local`/`documents.algorithm.v1` for the algorithm and keep `opencode`/`unknown`/`documents.v2` for OpenCode.
5. Extend the request structs (`storage.rs:67-84`) and the UI payloads (`DocumentAuthoring.tsx:106,116`) with company, role and whatever Q3 decides; add the confirmation inputs; add user-facing copy for the `primary_cv_*` and `no_*requirements` error codes.
6. Rework gates and copy: `App.tsx:650-658`, `:110`, `DocumentAuthoring.tsx:23,128,143,212`, then update `App.test.tsx`, `DocumentAuthoring.test.tsx`, `session_tests.rs`, `operation_tests.rs`.
7. Company information per Q3/Q4: the lowest-risk first slice is extracting the posting's company section (reuse `evaluation/filter.rs` heading and phrase detection) into a user-confirmable field, then extending `compose_cover_letter` (`documents.rs:1074-1110`) with a fixed-pattern sentence. If OpenCode mode should also tailor to the company, pass the same confirmed company, role and description into `opencode::documents_prompt*` and bump `DOCUMENTS_PROMPT_VERSION`.
8. Update ADR 0009 (or add ADR 0011), `README.md` generation sections, and `CONTEXT.md`.
9. Verification per slice: `npm run typecheck`, `npx vitest run`, `cargo test --manifest-path src-tauri/Cargo.toml -j 2`; with Postgres available set `JOBFINDER_TEST_DATABASE_URL`; run `scripts/check-cv-pdf.py` if letter length or layout changes.
