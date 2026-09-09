# jobFinder

Windows-first Tauri v2 desktop application foundation, with React, TypeScript, Vite, and a Rust/sqlx backend. This implements setup diagnostics from [#8](https://github.com/peterle95/jobFinder/issues/8), the read-only source boundary from [#9](https://github.com/peterle95/jobFinder/issues/9), local Evaluation persistence from [#10](https://github.com/peterle95/jobFinder/issues/10), and the pinned OpenCode adapter from [#11](https://github.com/peterle95/jobFinder/issues/11), as bounded phases of [#7](https://github.com/peterle95/jobFinder/issues/7). It is separate from the throwaway glass prototype.

## Run on Windows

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

WebView2 is still a runtime prerequisite. Signing, installers, updates, and release packaging are later work. `npm run dev` opens only a browser preview at `http://127.0.0.1:1420`; saving and diagnostics are disabled there, not simulated.

## Local setup and recovery

1. Enter absolute, existing repository and OpenCode working directories. Add up to 64 explicit CV/supporting-material files, one absolute path per line. The saved repository tree plus those exact files form the source allowlist; external selected files do not authorize siblings. The read-only source boundary and writable working directory cannot overlap.
2. Enter a local PostgreSQL host, port, database, and user. Only `127.0.0.1`, `::1`, and `localhost` are accepted; `localhost` is pinned to `127.0.0.1` without DNS. URLs, remote hosts, and alternate loopback spellings are rejected before connecting. Database/user names are restricted to 1-63 ASCII letters, digits, underscores, and hyphens in this phase.
3. If password authentication is required, set a password environment variable outside jobFinder and enter **its name**, not its value. Restart the desktop app after changing its environment. An empty variable-name field means no password; there is no implicit `PGPASSWORD` or pgpass fallback. Do not put credentials in repository files or command history. Model/provider configuration remains entirely external.
4. Select **Save & check setup**. Checks also run on launch and via **Check saved settings**; they always use saved configuration, never unsaved edits. PostgreSQL reachability and schema readiness are reported separately. The schema check verifies and automatically applies embedded forward-only migrations. Review the separately displayed **Saved source boundary** before selecting **Check selected sources**.

Windows drive types are checked with `GetDriveTypeW` before source metadata: remote/mapped and unsupported drives are invalid, while disconnected/unavailable drives are unavailable with reconnect guidance. Each path component is inspected without following its reparse target; supported links are resolved only after checking their target's drive and path prefix. UNC/device targets, unsupported reparse points, parent traversal (`..`), and cyclic/excessively nested links fail closed. Paths are canonicalized when saved. A changed link target invalidates the saved boundary, and each opened Windows file handle is resolved again before bytes are read.

The `snapshot_sources` Tauri command accepts requested paths but authorizes them only against a coherent saved configuration. It opens regular files read-only, captures owned bytes, canonical source identity, length, and modification time, and returns the whole batch only if every source succeeds. Each file is limited to 16 MiB and a batch to 64 MiB. Captured bytes remain independent if the source later changes or disappears.

The Rust storage boundary exposes four additional Tauri commands; no Evaluation UI is delivered in this phase:

- `create_evaluation` accepts a posting and requested source paths. Rust validates the request, authorizes and captures every source through the existing read-only boundary, connects and migrates before use, then atomically stores the Evaluation and ordered snapshots.
- `persist_run` appends one Run and its ordered, binary-safe diagnostics transactionally. Prompt text/version, event-contract version, resolved model, effort, lifecycle, timestamps, and an optional prior Run are retained. A prior Run must already belong to the same Evaluation.
- `load_evaluation` returns the posting, accepted-report placeholder, ordered snapshots, Runs, and diagnostics as one aggregate.
- `delete_evaluation` deletes only the requested Evaluation; its snapshots, Runs, and diagnostics are removed with it, while unrelated Evaluations remain.

The initial embedded sqlx migration creates these relationships. Submitted posting and snapshot rows are sealed in the creation transaction and protected by database triggers from later changes. Run inputs/metadata and diagnostics are also protected; lifecycle/timestamp fields remain available for later Run lifecycle work. The nullable JSONB accepted-report field is schema-only in this phase. Child-history deletion is allowed through owning-Evaluation deletion, not through the command API.

Nonsecret JSON settings live at `%APPDATA%\local.jobfinder.desktop\config.json`, using Tauri's per-user app configuration directory. WebView2 also persists browser profile/cache data under `%LOCALAPPDATA%\local.jobfinder.desktop`, Tauri's `app_local_data_dir()`. These names describe the Windows Roaming/Local AppData Known Folders; overriding environment variables does not redirect Tauri's Known Folder resolution. With this app's default window configuration (no `dataDirectory` override), Tauri passes its app-local-data directory directly to WebView2, without adding a profile suffix. This was verified in Tauri 2.11.5 `src/manager/webview.rs` (`prepare_webview`) and Wry 0.55.1 `src/webview2/mod.rs` (`create_environment`). WebView2 can create internal subdirectories there and begins writing as the window starts, before the setup form loads.

Rust obtains source paths from saved configuration and persistence paths from Tauri, not unsaved frontend state. Save and reload validation reject source/working directories equal to, containing, or contained by either persistence location, including resolved link aliases and not-yet-created persistence paths. Explicit source files inside persistence or the writable working directory are also rejected. A `WEBVIEW2_USER_DATA_FOLDER` override is rejected at startup before any window opens: unset it and restart so the default WebView2 data folder is used. Config writes use a same-directory temporary file, flush to disk, and atomic replacement through `tempfile`; invalid saves do not truncate previous settings. Settings are not encrypted. Keep filesystem permissions private to your account.

If a saved file is malformed or contains unknown fields, it is rejected rather than partially loaded. Correct it or save valid settings to replace it. A linked/nonregular config file must be moved aside. For unavailable storage, check folder permissions, disk space, and file locks. Error responses contain fixed recovery messages, never raw filesystem/database/process errors or command output.

| Check | Meaning and recovery |
| --- | --- |
| Configuration | **Missing:** no saved settings or a directory is gone. **Invalid:** malformed settings, remote/unsupported drives or paths, or unsafe persistence containment. **Unavailable:** disconnected drives, folder access, or storage failure. Correct setup or restore local folder access. |
| OpenCode | Searches absolute PATH entries for `opencode.exe` on Windows and requires exactly version `1.18.30`. The direct, no-shell `--version` check has a three-second deadline; output is retained internally for classification but withheld from setup messages. Missing, incompatible, failed, and unavailable checks are distinct. `.cmd`/`.bat` wrappers are deliberately unsupported. |
| PostgreSQL | Uses sqlx to connect to the pinned loopback address and run `SELECT 1`, within four seconds. This remains a separate reachability check and does not create a database. Missing config/password variable, invalid authentication/settings, and unavailable/timed-out service are distinct. SQLSTATE connection errors (class `08`), insufficient resources (class `53`), and shutdown/recovery codes `57P01`-`57P03` report unavailable with retry-after-recovery guidance, not invalid settings. Other database errors, including authentication codes `28P01`/`28000`, report invalid. All guidance is fixed and redacted. Inherited `PGOPTIONS` is rejected. TLS is disabled for loopback-only access. |
| Migrations | Connects through the same bounded settings and runs embedded sqlx migrations before reporting **ready**. Missing settings/credentials, invalid settings or migration state, unavailable/recovering PostgreSQL, and success are distinct. Migration errors recommend backup, ownership, and disk-space checks without displaying server details. Migrations are forward-only and rerun safely after restart/recovery. The app does not create the configured database or user. |

Diagnostics cannot reliably tell whether an unreachable PostgreSQL service is uninstalled, stopped, or firewalled; these cases are reported as **unavailable**, not falsely as missing software.

## Checks

```powershell
npm run typecheck
npm run build
npm test
cargo check --manifest-path src-tauri/Cargo.toml -j 2
cargo test --manifest-path src-tauri/Cargo.toml -j 2
npm run tauri -- build --debug --no-bundle
npm run desktop:smoke
```

- Frontend interaction smoke: production shell, first-run diagnostics, source-path editing, saved-boundary review, snapshot checking, form save/reload, recovery/redaction, and explicit browser-only mode (Vitest, jsdom, Testing Library).
- Rust smoke: actual Tauri IPC load/save/diagnostics/snapshotting, legacy configuration loading, frozen bytes, allowed and denied reads, traversal and junction escapes, retargeted saved paths, read-only files, size bounds, atomic replacement, both persistence boundaries, fixed storage validation/recovery classification, fake drive classification, failed writes, malformed/secret fields, remote DB rejection, bounded fake PostgreSQL ErrorResponses, pinned OpenCode invocation and fixture streams, and subprocess success/spawn/timeout behavior. Fake server tests exercise the sqlx connection seam directly. One ignored test is a sleeping subprocess fixture invoked by the timeout test.
- Optional PostgreSQL integration: set `JOBFINDER_TEST_DATABASE_URL` to an administrator database URL before `cargo test`. The test creates a uniquely named disposable database (never drops the configured administrator database), exercises migration failure/recovery and idempotence, binary persistence, same-Evaluation Run links, rejected cross-Evaluation links, database-enforced immutability, restart through a fresh pool, isolated deletion, then closes pools and drops only the generated database. Without the variable it prints a clear skip message and returns; no PostgreSQL server, `psql`, Docker, or testcontainers are installed or started.
- Windows desktop smoke: rebuild with a unique disposable app identifier, then launch with an empty PATH. Windows UI Automation asserts rendered setup controls and four real IPC diagnostic messages; the script also verifies the identifier's default WebView2 folder. It cleans up only that identifier's Known Folder data and restores the normal build afterward. This extra build avoids relying on ineffective `APPDATA`/`LOCALAPPDATA` environment overrides. Requires an interactive Windows desktop. It does not install a driver/browser or use your saved settings.
- `npm test` includes the existing prototype regression self-check with its corrected path.

Real mapped-network-drive/UNC-share behavior, human visual/keyboard review, and release delivery need separate manual acceptance. Drive rejection is tested with fake classifications and local link fixtures, not an actual network connection. PostgreSQL success is exercised only when `JOBFINDER_TEST_DATABASE_URL` is supplied. The shell does not claim the full parent specification or an Evaluation workflow is complete.

## Phase boundary

Delivered through Phase 4: production setup shell, nonsecret local configuration, bounded readiness diagnostics, persisted source allowlist, read-only snapshot capture, embedded forward-only PostgreSQL migrations, durable Evaluation/source/Run/diagnostic relationships, immutable submitted inputs, isolated Evaluation deletion, and a pinned OpenCode `1.18.30` adapter. `run_opencode` invokes `run --format json` directly in the saved working directory, sends the prompt over stdin, and inherits external model/provider configuration. Its request also carries source identities authorized again against the saved boundary and an optional positive `timeoutMs`. The adapter concurrently drains bounded stdout/stderr, streams normalized activity and diagnostic byte-count notices, and keeps retained raw bytes in the Rust result for persistence without serializing them into the Tauri response. Final envelopes require resolved model/effort plus a strict report shape covering score, recommendation, weighted Criteria, Evidence, uncertainty/conflicts, strengths, gaps, actions, and linked sources; local Evidence must reference an authorized selected source, and every non-unknown Criterion requires Evidence. Timeout, exit, malformed, incompatible, incomplete, I/O, and diagnostic-overflow outcomes fail closed.

Not delivered: an Evaluation/history UI, model/provider management, persisted report acceptance/scoring/Evidence behavior, Generated Documents, retry/process-tree cancellation execution, and signed packaging/updates. Later children #12-16 remain. There are no fake Evaluations, scores, or Runs in the production shell.

For the design study only, run `npm run prototype` and open `http://127.0.0.1:4173/prototypes/glass/prototype-glass.html`. Its data and behavior are simulated; do not confuse it with the desktop application.
