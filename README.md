# jobFinder

Windows-first Tauri v2 desktop application foundation, with React, TypeScript, Vite, and a Rust/sqlx backend. This implements setup diagnostics from [#8](https://github.com/peterle95/jobFinder/issues/8), the read-only source boundary from [#9](https://github.com/peterle95/jobFinder/issues/9), local Evaluation persistence from [#10](https://github.com/peterle95/jobFinder/issues/10), the pinned OpenCode adapter from [#11](https://github.com/peterle95/jobFinder/issues/11), and the first Evaluation path from [#12](https://github.com/peterle95/jobFinder/issues/12), as bounded phases of [#7](https://github.com/peterle95/jobFinder/issues/7). It is separate from the throwaway glass prototype.

## Develop on Windows

Prerequisites (install yourself): Node.js 22.12+ with npm, Rust stable with the MSVC toolchain, Visual Studio C++ Build Tools/Windows SDK, and Microsoft Edge WebView2 Runtime. The Windows desktop smoke script and local-junction Rust test also require PowerShell 7 (`pwsh`). OpenCode and PostgreSQL are **not** needed to launch the shell; missing prerequisites appear as diagnostics.

From the repository root in PowerShell:

```powershell
npm ci
npm run desktop:icons
npm run tauri -- dev
```

The icon command generates ignored platform assets from `src-tauri/app-icon.svg`. Run it before the first Rust check/build. No system prerequisites are installed by these commands.

Build a self-contained development executable with embedded frontend assets (not an installer):

```powershell
npm run tauri -- build --debug --no-bundle
& .\src-tauri\target\debug\jobfinder.exe
```

`npm run dev` opens only a browser preview at `http://127.0.0.1:1420`; saving and diagnostics are disabled there, not simulated.

## Install and update on Windows

Download the signed `jobFinder_<version>_x64-setup.exe` from the GitHub release and run it as the Windows user who will use jobFinder. The thin, per-user NSIS installer installs the production frontend and Rust runtime. If WebView2 is missing, it downloads the bootstrapper and runs its visible installer. No Node.js, Rust, Visual Studio, or development checkout is needed to install jobFinder. PostgreSQL and OpenCode are never silently installed.

Evaluation requires a Jev API key entered in setup and selected career materials. Postgres and OpenCode are optional add-ons. Without Postgres, Evaluations and Confirmations run in memory, history stays empty, and Remembered Qualifications are disabled. Session work is discarded on restart or when Postgres connects; it is never migrated. CV/cover-letter generation requires an accepted, Postgres-backed Evaluation and available OpenCode. The status pill links to setup and shows which add-ons are missing.

## Generate and export a CV

After an accepted, Postgres-backed Evaluation, select **Generate CV** (requires OpenCode). The editable Markdown sits beside a formatted preview, following option A selected in [#34](https://github.com/peterle95/jobFinder/issues/34). Edits update the preview immediately; **Save CV** keeps them in jobFinder and **Copy CV** copies the Markdown.

Choose English or German under **CV facts & language**. Confirm missing details, including month/year dates for experience. Each fact applies to this CV unless you select **Offer this fact for future CVs**; you must confirm a reusable fact before another CV uses it. **Resolve for this CV** records which detail supersedes conflicting information. Fact corrections preserve existing document text and the accepted Evaluation; use the existing Confirmation / Recalculate flow to change the score.

OpenCode reviews the inputs before generation and checks the resulting draft for unsupported claims. The CV writer uses the text-extraction limits described below; supply text or confirmed facts for unsupported binary material. Rust counts overlapping experience months once and detects gaps of six months or more from the review's dated roles. OpenCode checks the ten finding categories in ADR 0006, including missing requirements, office presence, skills, impact, and vague contributions. AI interpretation can miss evidence; inspect the excerpts and advice. A failed check preserves your draft and marks its findings as needing a check.

Draft checks run after Markdown edits and send the draft, posting, frozen career text, relevant qualification verdicts, and confirmed facts to your configured OpenCode provider. **Recheck CV** retries a failed check or reviews facts before generation. You can dismiss or restore a finding for this CV. Select text in the Markdown editor to request a rewrite, then accept or reject the proposal. Rewrites do not confirm new facts. Generating over an existing document requires **Replace**; a new generation retains its own Run provenance.

Select **Print / Save as PDF** beside Save/Copy, choose **Microsoft Print to PDF** on Windows, and choose a destination. Use A4 paper and turn off print headers and footers. Export includes the current draft, even unsaved edits, and prints only the CV in black on white. The native dialog controls final pagination; no PDF is saved until you confirm it. Rendering and PDF export are local. Cover letters remain editable/copyable Markdown.

## Jev Evaluation and privacy

**Jev evaluates, OpenCode writes, Rust scores.** Jev / TypeSafe makes structured fit decisions; it never writes report prose, scores, or evidence excerpts. Rust segments the posting, extracts text from persisted snapshots, retrieves career chunks, builds the report, validates provenance, and computes the final score and recommendation.

Enter the key in the setup form and select **Save & check setup**. The password field is cleared when submitted; the key is saved in the OS credential manager, never in `config.json`, PostgreSQL, diagnostics, or request summaries. A legacy `JEV_API` environment value is imported only when no OS-stored key exists. An unavailable credential store fails closed. jobFinder does not automatically load `.env`.

**Career text and retrieved saved corrections leave the device when Jev Evaluation is enabled.** Requests go to `https://api.typesafe.ai/v1/systemone` with `jev-latest`: one classification batch, then one matching batch with an atomic decision per requirement/retrieved-chunk pair and per requirement/retrieved-correction pair (plus explicit work-authorization checks where applicable). Each decision is bound to the frozen chunk or saved statement that Rust may cite; conflicting positive/negative career decisions become conflicts, and contradictory authorization stays unknown. Shared batch state sends each retrieved source only once. Only posting segments, retrieved career text, and retrieved correction statements/verdicts are sent; local source paths, database credentials, diagnostics, and unrelated files are excluded. The authenticated readiness check sends a fixed connection-check string, no career text. Document generation separately uses your externally configured OpenCode provider.

Limits: 64 retained requirement segments of 2,000 characters, 100 frozen text chunks of 2,000 characters with a 200 KB total text budget, and top-6 retrieval without embeddings. Retrieval ranks shared keywords but fills unused slots even without overlap, so small CVs reach semantic comparison intact. Jev compares meaning across paraphrases and English/German wording; explicit professional language proficiency can support communication skills, but does not establish native fluency, certificates, or specialist speaking/writing skills. Supported inputs are UTF-8 TXT, Markdown, JSON, and simple HTML text runs. PDF/DOCX, invalid UTF-8, and binary material take the `unsupported-binary` path: missing evidence is unknown, with an action to supply text. Long inputs are capped in stable source order; top-6 retrieval can still miss synonyms in larger inputs. Strong CV verdicts require confidence ≥0.70; partials require ≥0.50. Work authorization requires explicit matching requirement and evidence, never nationality/residence inference; protected-characteristic Criteria are rejected.

Evaluations reuse exact saved corrections locally and compare up to six other saved statements per requirement by meaning. Semantic corrections require confidence ≥0.85 and must resolve the whole requirement; conflicting saved verdicts stay unknown. A Have-not answer for a higher level or compound qualification cannot automatically negate a lower level or single component. Per-Evaluation confirmations and exact saved answers take priority; work authorization corrections remain exact-only. Each applied correction shows its original saved statement and whether it matched exactly or by equivalent meaning. CV-supported results show a **CV / career materials** label and their cited file/passage. Semantic matches can be overridden with Have / Have not and Recalculate. To apply the improved matcher to an existing posting, reopen it from history and select **Start Evaluation** to create a new report using the current saved corrections and career materials.

Select **Start Evaluation** to filter the posting locally before Jev. English and German section and phrase rules remove clear responsibilities, company background, benefits, application instructions, job-ad metadata, and duplicate requirements within a section. Markdown and inline headings are supported. Ambiguous items remain for Jev to classify by meaning, including unfamiliar wording and headingless qualifications. Only required or preferred qualifications proceed to CV matching and scoring; duties are excluded even when Jev classifies them as responsibilities. Missing CV keywords never exclude a requirement. The filter scans up to 2,048 segments and sends at most 64 retained items. Both limits are visible in the filter output. Required qualifications receive weight 3 and preferred qualifications weight 1, normalized to 100%. Have / have-not corrections, remembered qualifications, and evidence thresholds remain available as before.

The **Requirement selection** panel shows retained/excluded counts. **View filter details** expands the text and reasons in place, including during an active Run; it no longer creates a native window or depends on cross-window events. Each new Run saves this output as a `requirement_filter` diagnostic and renders it when reopened from history, including failed Runs. Evaluation activity shows the newest Run first, with raw provider responses available under **Technical details**. Runs use `evaluation.jev.v2` with the existing `jobfinder.jev.v1` report contract. Existing older reports remain available in history; retrying an older Run uses the current filter and its frozen posting and snapshots.

Weights are must-have ×3 / nice-to-have ×1, normalized to 100 by deterministic largest remainders (ties retain posting order; very small shares may round to zero). Scores use meets=1, partial=0.5, everything else=0, rounded; thresholds 80/60/40/20 map to Strong/Good/Partial/Weak/Insufficient. No scoreable requirements yields an accepted unknown report. Each request has a 30-second timeout, a 2 MiB response/request cap, and at most three exponential retries with jitter for 429/529 only. Cancellation aborts in-flight requests and retry waits; a default 240-second overall Run limit bounds both batches.

Runs retain `evaluation.jev.v2`, `jobfinder.jev.v1`, the actual returned model, validated choices/probabilities/confidences, and `effort=structured-decision` as a compatibility value, not LLM effort. A no-requirements Run uses `model=not_called`. The prompt column contains a deterministic request summary, not a career-text dump. Retry reads only persisted posting/snapshot bytes and links a new Run; a failed retry preserves the prior accepted report.

To upgrade, exit jobFinder, download a newer signed installer, and run it for the same Windows user. The installer rejects downgrades and preserves `%APPDATA%\local.jobfinder.desktop\config.json`, `%LOCALAPPDATA%\local.jobfinder.desktop`, and the configured local PostgreSQL database. On first launch after upgrade, the existing migration check applies any embedded forward-only migration before Evaluation storage is used. This preserves Evaluations, Runs, Evidence, and Generated Documents through supported migrations. There is no automatic-update service in v1.

To recover from a failed upgrade or setup check, keep the existing app-data folders and database intact, reinstall the same-or-newer signed release, then use **Check saved settings**. Back up the local database before resolving a migration diagnostic; migrations never roll back. If the installer signature is not valid, do not install it.

## Release maintainers

Push a `v<version>` tag only when `package.json`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json` share that version. The release workflow requires the `JOBFINDER_CODESIGN_CERTIFICATE_BASE64` and `JOBFINDER_CODESIGN_PASSWORD` GitHub secrets: a base64-encoded Authenticode PFX and its password. It signs every Windows bundle target with SHA-256 and an RFC 3161 timestamp, verifies the installer signature, and publishes only the NSIS installer. Missing signing credentials fail the build rather than publishing an unsigned artifact.

## Local setup and recovery

**Remembered Qualifications** sits at the top of Settings as a compact saved-answer summary. Click the card heading to browse, search, or remove qualifications; the list scrolls within the expanded card.

1. Enter your Jev key, absolute repository path, and up to 64 CV/supporting-material paths, one existing file per line. The repository tree plus those exact files form the source allowlist; external selected files do not authorize siblings.
2. Select **Save & check setup**. The working directory defaults to `%APPDATA%\local.jobfinder.desktop\working` and is created on save. Database defaults are `127.0.0.1:5432`, database `jobfinder`, role `jobfinder`. **Advanced local settings** lets you override these nonsecret values. Only `127.0.0.1`, `::1`, and `localhost` are accepted; `localhost` is pinned to `127.0.0.1` without DNS.
3. You can evaluate now in a local session. For durable history and Remembered Qualifications, optionally install/start PostgreSQL, then use **One-time PostgreSQL setup**. Enter a local superuser and password and select **Create local database**. jobFinder creates a dedicated, non-superuser role with a cryptographically random password, creates its database, and applies embedded migrations. The generated password lives in the OS credential manager; administrator credentials are never saved. Existing unrelated roles/databases are rejected, not overwritten. Interrupted provisioning can resume using the saved application password. New history starts empty; prior session work is discarded.
4. Checks run on launch, after saving, and via **Check saved settings**; they use saved configuration. Review **Saved source boundary** before selecting **Check selected sources**. OpenCode model/provider configuration remains external.

Old eight-key configuration files migrate on load to `schemaVersion: 2`, preserving directories and database identity. The old password environment variable must be available once; its value moves to the credential store, and `passwordEnv` disappears from the new JSON. An empty legacy variable name preserves passwordless authentication. One atomic `config.json.bak` retains the original nonsecret JSON. Missing credentials or a failed write leave the original configuration available for retry.

OpenCode discovery follows `JOBFINDER_OPENCODE_PATH` → absolute PATH entries → npm installation bins (including native optional packages) → bounded `where.exe`. The override must name an absolute native executable; an invalid override fails closed. Repair is guide-only: install `npm install -g opencode-ai` yourself, or point the override at the native binary, then restart. A discovered executable must answer `--version`; shell wrappers are not executed.

Windows drive types are checked with `GetDriveTypeW` before source metadata: remote/mapped and unsupported drives are invalid, while disconnected/unavailable drives are unavailable with reconnect guidance. Each path component is inspected without following its reparse target; supported links are resolved only after checking their target's drive and path prefix. UNC/device targets, unsupported reparse points, parent traversal (`..`), and cyclic/excessively nested links fail closed. Paths are canonicalized when saved. A changed link target invalidates the saved boundary, and each opened Windows file handle is resolved again before bytes are read.

The `snapshot_sources` Tauri command accepts requested paths but authorizes them only against a coherent saved configuration. It opens regular files read-only, captures owned bytes, canonical source identity, length, and modification time, and returns the whole batch only if every source succeeds. Each file is limited to 16 MiB and a batch to 64 MiB. Captured bytes remain independent if the source later changes or disappears.

The commands below use PostgreSQL when connected. Otherwise, the command layer keeps frozen inputs, Runs, and sealed reports in one process-local session; listing history returns empty. Recalculate creates a new Run in either mode. Session Confirmations never save or match Remembered Qualifications, and no Evaluation data is written to disk.

The Rust storage boundary exposes six additional Tauri commands, plus a first Evaluation desk in the frontend:

- `create_evaluation` accepts a posting and requested source paths. Rust validates the request, authorizes and captures every source through the existing read-only boundary, connects and migrates before use, then atomically stores the Evaluation and ordered snapshots.
- `persist_run` appends one Run and its ordered, binary-safe diagnostics transactionally. Prompt text/version, event-contract version, resolved model, effort, lifecycle, timestamps, and an optional prior Run are retained. A prior Run must already belong to the same Evaluation.
- `start_evaluation` validates the posting, snapshots sources through the read-only boundary, stores the Evaluation, and calls Jev using text extracted directly from those persisted snapshots. It streams lifecycle events and atomically persists the terminal Run, validated decision diagnostics, and the Rust-built report. It needs neither OpenCode nor temporary snapshot files. Only a schema-valid, provenance-bound report is accepted; Rust recomputes scores and recommendations and rejects protected-characteristic Criteria.
- `load_evaluation` returns the posting, accepted report, ordered snapshots, Runs, and diagnostics as one aggregate.
- `list_evaluations` returns up to 100 recent Evaluation titles, lifecycles, timestamps, scores, and recommendations; it never transfers reports, snapshots, or Runs.
- `delete_evaluation` deletes only the requested Evaluation; its snapshots, Runs, and diagnostics are removed with it, while unrelated Evaluations remain.

The initial embedded sqlx migration creates these relationships. Submitted posting and snapshot rows are sealed in the creation transaction and protected by database triggers from later changes. Run inputs/metadata and diagnostics are also protected; lifecycle/timestamp fields remain available for later Run lifecycle work. The accepted report is written once by `start_evaluation` and then immutable. Child-history deletion is allowed through owning-Evaluation deletion, not through the command API.

Nonsecret JSON settings live at `%APPDATA%\local.jobfinder.desktop\config.json`, using Tauri's per-user app configuration directory. WebView2 also persists browser profile/cache data under `%LOCALAPPDATA%\local.jobfinder.desktop`, Tauri's `app_local_data_dir()`. These names describe the Windows Roaming/Local AppData Known Folders; overriding environment variables does not redirect Tauri's Known Folder resolution. With this app's default window configuration (no `dataDirectory` override), Tauri passes its app-local-data directory directly to WebView2, without adding a profile suffix. This was verified in Tauri 2.11.5 `src/manager/webview.rs` (`prepare_webview`) and Wry 0.55.1 `src/webview2/mod.rs` (`create_environment`). WebView2 can create internal subdirectories there and begins writing as the window starts, before the setup form loads.

Rust obtains source paths from saved configuration and persistence paths from Tauri, not unsaved frontend state. Save and reload validation reject source/working directories equal to, containing, or contained by either persistence location, including resolved link aliases and not-yet-created persistence paths. The sole exception is the default `working` child of the configuration directory; repository and selected files remain excluded from all app persistence. Explicit source files inside persistence or the writable working directory are rejected. A `WEBVIEW2_USER_DATA_FOLDER` override is rejected at startup before any window opens. Config writes use a same-directory temporary file, flush to disk, and atomic replacement through `tempfile`; invalid saves do not truncate previous settings. Nonsecret settings are not encrypted; credentials use the OS secret store, namespaced by the app identifier.

If a saved file is malformed or contains unknown fields, it is rejected rather than partially loaded. Correct it or save valid settings to replace it. A linked/nonregular config file must be moved aside. For unavailable storage, check folder permissions, disk space, and file locks. Error responses contain fixed recovery messages, never raw filesystem/database/process errors or command output.

| Check | Meaning and recovery |
| --- | --- |
| Configuration | **Missing:** no saved settings or a directory is gone. **Invalid:** malformed settings, remote/unsupported drives or paths, or unsafe persistence containment. **Unavailable:** disconnected drives, folder access, or storage failure. Correct setup or restore local folder access. |
| Jev / TypeSafe | **Missing:** enter a Jev key in setup. **Invalid:** HTTP 401 or incompatible structured contract. **Unavailable:** locked credential store, network/timeout/service failure, or exhausted retries. **Ready:** a lightweight authenticated choice request succeeded. Keys and server error bodies are withheld. |
| OpenCode | Uses the discovery order above and accepts any installed version that answers `--version`. The direct, no-shell `--version` check has a three-second deadline. Missing, incompatible, failed, and unavailable checks are distinct. `.cmd`/`.bat` wrappers are unsupported. |
| PostgreSQL | Uses OS-stored credentials and sqlx to run `SELECT 1` at the pinned loopback address within four seconds. Provisioning runs only after the explicit administrator prompt; its database operations and migrations share a 20-second timeout, with serialized role/database creation. Synchronous OS credential-manager calls must return before the timeout can be observed. Connection/resource/recovery errors report unavailable; authentication errors report invalid. Inherited `PGOPTIONS` is rejected; TLS is disabled for loopback-only access. |
| Migrations | Connects through the same bounded settings and applies embedded forward-only migrations before reporting **ready**. Missing credentials, invalid migration state, and unavailable service are distinct. Recovery guidance recommends backup, ownership, and disk-space checks without displaying server details. |

Diagnostics cannot reliably tell whether an unreachable PostgreSQL service is uninstalled, stopped, or firewalled; these cases are reported as **unavailable**, not falsely as missing software.

## Checks

```powershell
npm run typecheck
npm run build
npm test
cargo check --manifest-path src-tauri/Cargo.toml -j 2
cargo test --manifest-path src-tauri/Cargo.toml -j 2
cargo test --manifest-path src-tauri/Cargo.toml --test credential_store -- --ignored
npm run tauri -- build --debug --no-bundle
npm run desktop:smoke
npm run release:smoke
```

- Frontend interaction smoke: production shell, first-run diagnostics, source-path editing, saved-boundary review, snapshot checking, Evaluation start/report rendering with provenance, failure/redaction behavior, form save/reload, recovery/redaction, and explicit browser-only mode (Vitest, jsdom, Testing Library).
- Session fallback IPC: submit, frozen Evidence, have/partially-have/have-not recalculation, stale and cross-Evaluation Run rejection, no remembered reuse, document gating, missing-key/outage failure, empty history, restart loss, and a before/after disk-content comparison. Frontend checks cover each add-on combination, disabled generation, Jev setup gating, and discarding the displayed session report when Postgres connects. The optional PostgreSQL E2E also checks discard-on-connect without migration.
- Rust smoke: actual Tauri IPC load/save/diagnostics/snapshotting, legacy configuration loading, frozen bytes, allowed and denied reads, traversal and junction escapes, retargeted saved paths, read-only files, size bounds, atomic replacement, both persistence boundaries, fixed storage validation/recovery classification, product-owned score aggregation/normalization, protected-characteristic rejection, fake drive classification, failed writes, malformed/secret fields, remote DB rejection, bounded fake PostgreSQL ErrorResponses, pinned OpenCode invocation and fixture streams, and subprocess success/spawn/timeout behavior. Fake server tests exercise the sqlx connection seam directly. `JOBFINDER_FAKE_OPENCODE=success|failure` selects the deterministic adapter fake used by orchestration tests; production never sets it. One ignored test is a sleeping subprocess fixture invoked by the timeout test.
- Optional PostgreSQL integration: set `JOBFINDER_TEST_DATABASE_URL` to an administrator database URL before `cargo test`. Each integration test creates a uniquely named disposable database (never drops the configured administrator database). The storage test exercises migration failure/recovery and idempotence, binary persistence, same-Evaluation Run links, rejected cross-Evaluation links, database-enforced immutability, restart through a fresh pool, isolated deletion, then closes pools and drops only the generated database. The Evaluation E2E invokes the production `start_evaluation` command through Tauri IPC with the fake adapter, captures streamed lifecycle events, verifies the accepted report/score/provenance and frozen snapshots across reload, covers the failure path without a report, then drops only the generated database. Without the variable each prints a clear skip message and returns; no PostgreSQL server, `psql`, Docker, or testcontainers are installed or started.
- Windows desktop smoke: rebuild with a unique disposable app identifier, then launch with an empty PATH. Windows UI Automation asserts rendered setup controls and four real IPC diagnostic messages; the script also verifies the identifier's default WebView2 folder. It cleans up only that identifier's Known Folder data and restores the normal build afterward. This extra build avoids relying on ineffective `APPDATA`/`LOCALAPPDATA` environment overrides. Requires an interactive Windows desktop. It does not install a driver/browser or use your saved settings.
- Release smoke: build the NSIS installer, verify its Authenticode signature, silently install it under a disposable per-user identifier, launch the installed shell, then silently run a newer build over it and confirm the existing configuration is retained. It requires an interactive Windows desktop, release-signing environment variables, and a disposable app-data identifier. Before publishing, run one configured Evaluation with valid `JEV_API`, a disposable local PostgreSQL database, and OpenCode absent; then check that documents require OpenCode and retry preserves frozen inputs and the prior report.
- `npm test` includes the existing prototype regression self-check with its corrected path.

Real mapped-network-drive/UNC-share behavior and human visual/keyboard review need separate manual acceptance. Drive rejection is tested with fake classifications and local link fixtures, not an actual network connection. PostgreSQL success is exercised only when `JOBFINDER_TEST_DATABASE_URL` is supplied. The shell does not claim the full parent specification is complete.

## Phase boundary

Delivered: setup, bounded diagnostics, read-only snapshot capture, durable PostgreSQL Evaluation/Run history, immutable inputs, generated-document editing, and the Jev Evaluation pipeline (#23). OpenCode's version-tolerant adapter is documents-only: it invokes `run --format json` without a shell, sends prompts over stdin, and validates bounded document envelopes. `generate_documents` still prepares temporary frozen copies and protects saved edits. Jev and OpenCode both fail closed on malformed, incomplete, timeout, and I/O failures.

Not delivered: model/provider management or automatic updates. Signed Windows packaging and manual in-place updates are delivered. Offline test seams are `JOBFINDER_FAKE_JEV=success|failure|low_confidence|rate_limit|malformed` (also `incomplete` for persistence recovery tests) and `JOBFINDER_FAKE_OPENCODE=success|failure` for documents; never set these in production. Jev unit tests use local HTTP fixtures, not live TypeSafe. PostgreSQL tests require the explicit disposable-database environment described above.

For the design study only, run `npm run prototype` and open `http://127.0.0.1:4173/prototypes/glass/prototype-glass.html`. Its data and behavior are simulated; do not confuse it with the desktop application.
