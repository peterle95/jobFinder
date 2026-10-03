# Match qualification meaning and retain its source

The six-candidate retrieval limit is superseded by [0006-full-profile-qualification-matching.md](0006-full-profile-qualification-matching.md).

The whole-requirement-only policy and 0.85 selector-confidence gate are superseded by [0007-verified-qualification-coverage.md](0007-verified-qualification-coverage.md).

Exact-only reuse missed “professional working proficiency in English” for “Strong English communication skills”, so the existing Jev matching batch now also compares up to six retrieved Remembered Qualifications per Criterion, applying a verdict only when it resolves the whole requirement at confidence ≥0.85. Per-Evaluation Confirmations and exact saved answers take precedence; conflicting semantic verdicts stay unknown, have-not transfers require equivalent qualifications, work authorization remains exact-only for corrections, and keyword overlap alone still only suggests. Reports retain the saved statement and exact/semantic match kind, allow users to override semantic matches, and distinguish corrections from CV Evidence; this trades additional provider decisions and disclosure of retrieved saved statements for reusable corrections without adding embeddings or changing sealed reports.
