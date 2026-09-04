# Domain Docs

Engineering skills should consume this repo's domain documentation as follows.

## Before exploring

- Read `CONTEXT.md` at the repository root when it exists.
- Read ADRs in `docs/adr/` that touch the area being changed.
- If these files do not exist, proceed silently. The `/domain-modeling` skill creates them lazily when needed.

## Layout

This is a single-context repo:

```text
/
├── CONTEXT.md
├── docs/adr/
└── src/
```

Use the terminology defined in `CONTEXT.md` for domain concepts. If a change contradicts an existing ADR, call that out explicitly rather than silently overriding it.
