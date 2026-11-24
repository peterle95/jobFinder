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

These are scenarios for the Scorecard in [#98](https://github.com/peterle95/jobFinder/issues/98). Both languages request a CV and cover letter and exercise explicit Primary CV selection.

- **Direct draft:** use the pair's `posting.txt` as the requirement source. **Saved Evaluation:** use that posting's hand-written `evaluation.json` as the accepted report input to `compose_for_language`. InnoSolv uses the same German Criteria for both pairs, with both CVs frozen and the other language first. Only the selected Primary CV supplies wording.
- **Bare:** score without a Company Description or Prepared Paragraph expectation. **Full:** requests include the confirmed `companyDescriptions` phrase and are scored against the matching `prepared-<language>.md`; the generator does not yet accept Prepared Paragraphs. Requests use the company and role from `posting.labels.json`, the fixed date 2026-11-21, and no contact person. InnoSolv asks applicants not to send a letter; the Scorecard generates one only as a test.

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

`scorecard-expected.txt` tracks observed failures. Both German pairs pass CV completeness and integrity, and their letters pass form, language, length, source, and evidence checks. The full variants still fail the Prepared Paragraph check pending #105. Clean German bullet order, skills order for both pairs, and direct InnoSolv extraction also remain in the ratchet. The English failure baseline is unchanged.

Rendered drafts are written to `src-tauri/target/scorecard/<pair>-<source>-<variant>/`. Failed composition writes `composition-error.txt` instead.
