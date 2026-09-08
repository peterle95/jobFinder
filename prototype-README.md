# jobFinder — throwaway workspace study

Run from the repository root (Python 3 and npm; no installation step):

```sh
npm run prototype
```

Open **http://127.0.0.1:4173/prototypes/glass/prototype-glass.html?variant=A**. Stop with Ctrl+C.
The Python static server serves the repository directory locally; do not expose it to a network.

- **A — Split workspace:** draft and selected sources beside run activity and report.
- **B — Guided evaluation:** posting → evidence → review / Markdown.
- **C — Report-first desk:** history rail, primary report, expandable new brief.

Use `?variant=B` / `?variant=C`, the floating arrows, or keyboard left/right outside controls. Switching layouts retains in-memory edits; reloading clears all state. The switcher is always visible because this file is exclusively a prototype; do not deploy it as an application. The separate production foundation is documented in [README.md](README.md).

## Try it

1. Edit the posting and simulated paths; explicitly check the desired mock source files.
2. Start an evaluation. Watch ~5 seconds of timed activity, or cancel: incomplete runs have no report. Pick failure to simulate an invalid final payload.
3. Edit the draft, select success, and retry the incomplete evaluation. Inspect its frozen inputs and linked run IDs: retry does not use the new draft.
4. After success, inspect the fixed **78/100** sample, rationale, five criterion statuses, excerpts, local identifiers, and illustrative public links.
5. Generate a CV and/or cover letter; edit and copy Markdown. Start a different evaluation and switch history entries to check isolation. Repeated generation preserves edits.
6. Open the state JSON disclosure after actions or layout changes. Compare all three layouts on a narrow and a wide viewport.

All data is simulated, including model/effort (read-only, OpenCode-owned in the proposed product). Paths never access the filesystem. No OpenCode, database, storage, fetch, or background network calls exist. External reference links navigate only when clicked; copy writes only on request. Source snapshots and accepted reports remain fixed; documents are editable per evaluation. Failed/cancelled drafts remain in this mock history for retry, without an accepted report.

The report is a fixed layout specimen, not a computed assessment of edited inputs. Unselected local evidence becomes unknown in the criterion display, but the illustrative score is not recalculated. Alex Example is explicitly fictional; generated text uses placeholders, not inferred real personal facts. This is user decision support, not a hiring decision.

## Check

```sh
npm run prototype:check
```

One Node standard-library self-check covers model transitions, late completion after cancellation, frozen retry inputs, report/document isolation, repeat generation, score arithmetic, and UI JavaScript syntax. Browser interaction, clipboard behavior, visual quality, and accessibility still require manual review. Nothing here is a production implementation of tickets 3 or 4.
