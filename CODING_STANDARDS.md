# Coding standards

Rules for review agents, only where no automated check covers them. Each is checkable in a diff.

- **Comments:** state why, in at most 8 consecutive lines; longer rationale belongs in `docs/` or an ADR. Enforcement: `scripts/check-comments.mjs`.
- **Duplication:** a literal or logic duplicated in a change becomes a shared `const`/helper in that same change.
- **Middle-Man:** no identity delegators — remove or inline a function that only forwards its arguments unchanged to another function.
- **Naming:** use the terminology in `CONTEXT.md` for new or changed names.
