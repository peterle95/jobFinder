## Agent skills

### Issue tracker

Issues are tracked in GitHub Issues using the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, and `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

This is a single-context repo using root `CONTEXT.md` and `docs/adr/`. See `docs/agents/domain.md`.
Coding standards for review agents: see `CODING_STANDARDS.md`.

### Worktrees

When creating or entering a fresh worktree: run `npm run desktop:icons` before the first cargo build (gitignored `src-tauri/icons/`; see the `rust` job in `.github/workflows/ci.yml`), and run only one full `cargo test` per target directory at a time (parallel runs collide on the Windows test executable — `LNK1104`).
