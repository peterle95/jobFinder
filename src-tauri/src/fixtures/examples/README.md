# Bilingual Document Generator Example Set

These are the five pairs agreed in [#75](https://github.com/peterle95/jobFinder/issues/75). Nora Linden, both Primary CVs, the Prepared Paragraphs, and the two clean postings are fictional. No real Career Materials are included. CLAR AI is the copy/paste from [#74](https://github.com/peterle95/jobFinder/issues/74); InnoSolv is the existing LinkedIn fixture, moved without edits. Keep their pasted heading and whitespace quirks.

| Pair | Posting directory | Primary CV | Pair labels | What it exercises |
| --- | --- | --- | --- | --- |
| `clar-ai` | `clar-ai/` | `cv-en.md` | `en.labels.json` | No standalone qualification or responsibility heading; company-name false match |
| `innosolv-de` | `innosolv/` | `cv-de.md` | `de.labels.json` | German LinkedIn paste with glued headings |
| `clean-en` | `clean-en/` | `cv-en.md` | `en.labels.json` | Conventional English headings and an unsupported preference |
| `clean-de` | `clean-de/` | `cv-de.md` | `de.labels.json` | Conventional German headings and an unsupported preference |
| `innosolv-en` | `innosolv/` | `cv-en.md` | `en.labels.json` | Same German posting and Criteria, with English Document Language selected |

## Review inputs

These are scenarios for the Scorecard in [#98](https://github.com/peterle95/jobFinder/issues/98), not steps the current UI can complete. Under [ADR 0011](../../../../docs/adr/0011-built-in-default-document-generator.md), v3 still rejects a German Primary CV and has no Document Language override or Prepared Paragraph support.

- **Direct draft:** use the pair's `posting.txt` as the requirement source. **Saved Evaluation:** use that posting's hand-written `evaluation.json` as the accepted report input to `compose()`. InnoSolv uses the same German Criteria for both pairs, with Evidence from both frozen CVs. The English override selects only the English Primary CV as a wording source; likewise, the German pair quotes only the German Primary CV.
- **Bare:** omit the Prepared Paragraphs and Company Description. **Full:** use `prepared-en.md` or `prepared-de.md` and the confirmed `companyDescriptions` phrase for the chosen Document Language. The InnoSolv phrases are supplied by the fictional applicant, not extracted or translated by the generator. Use the company and role from `posting.labels.json` in both variants (role and company are available even in a bare draft). Use 2026-11-21 for the fixed Scorecard date and no contact person. InnoSolv asks applicants not to send a letter; render one here only to exercise the bilingual composition paths.

## Expected answers

- `posting.labels.json` lists exact excluded posting lines (ignoring outer whitespace), shared by all pairs for that posting. A glued line can contain a heading worth recognizing without itself qualifying as a requirement.
- The pair's `<language>.labels.json` lists top requirements in priority order. `postingLine` is the exact posting text, not a generated requirement or a saved Criterion title. `acceptedCvLines` are the exact English or German CV text that can support that requirement, not evidence of every subclaim in a multi-part posting line. Bullet text omits the Markdown `- ` marker.
- `relevantBulletsByJob` keys omit `### ` and include empty lists for jobs whose bullets can stay in their original order. `relevantSkills` names only items relevant to the posting, using the group names and exact item text in `cv-<language>.labels.json`. The CV-level labels list **all** Skills, without punctuation or list connectors.
- `fittingPreparedParagraphs` uses the exact `##` title (without the marker) as its fixture ID. It names the expected match or untagged fallback for each slot, not everything written in that language.

The labels are a human review reference, not generator output.

## Run the Scorecard

From the repository root, after generating the Tauri icons (`npm run desktop:icons`):

```sh
cargo test --manifest-path src-tauri/Cargo.toml documents::scorecard -- --nocapture --test-threads=1
```

Use `scorecard_clar_ai` in place of `documents::scorecard` to run just one pair. Each test runs all four combinations even if one fails. It lists each failed check with details, then flags **new** failures and expectations that are **now passing**. The same tests run in CI through `cargo test`.

`scorecard-expected.txt` tracks the remaining failures from the v3 starting point. German CV runs stop at `primary_cv_not_english`, so their checks are marked blocked. The English CV runs can check rendered documents, requirement extraction, and the CV lines explicitly recorded in the letter. v3 has no per-sentence language or source records, no slot provenance for checking reused CV lines, and no input for Prepared Paragraphs or the fixed date. `cv-slot-reuse` is tracked separately so the missing provenance doesn't hide failures in the rest of `cv-integrity`. Replace those limitations with the actual checks as v4 adds the needed inputs and records; remove an expectation when its check passes, not just to make CI green.

Rendered drafts are written to `src-tauri/target/scorecard/<pair>-<source>-<variant>/`. Blocked runs write `composition-error.txt` instead.
