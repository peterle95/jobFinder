# Implementation plan: company and role from the posting's first lines, and a job-specific opening

Date: 2026-11-17. Branch: `algo_v2` at commit `b3c832b`. Follows `docs/cover-letter-generation-plan-2026-11-16.md` (the feature these changes extend); its section 2.3 describes the built-in letter as it is today.

This plan changes no code by itself. It is written for an implementor who works step by step without the planning conversation. Line numbers are those of commit `b3c832b`; re-locate by the quoted text if they have moved.

Markers used below: **[V]** verified by reading the code or running a read-only command in this planning session; **[A]** assumed, the implementor must check before relying on it.

Vocabulary follows `CONTEXT.md`: Evaluation, Run, Generated Document, Career Materials, Document Generator, Company Description. One term is new and is proposed for `CONTEXT.md` in step 7: **Matched Technology** (a technology from jobFinder's built-in list that both the posting and the Primary CV name; the built-in cover letter names up to three in its opening).

---

## 1. The owner's request and decisions

The owner pasted a LinkedIn posting (section 7, verbatim) and asked: "The first row is the name of the company and the second row is the role. I want that those are automatically detected. Also the cover letter algorithm generation is good but I would like that the first paragraph mentions something from the specific job."

### Fixed by the owner (2026-11-17)

| # | Decision | Affects |
|---|---|---|
| O1 | Support both posting layouts: line 1 = company and line 2 = role (the LinkedIn copy layout), with today's "Role at Company" first-line rule kept as a fallback. Fields stay prefilled and editable as today. | Steps 1, 2 |
| O2 | The company name is kept exactly as written, including legal suffixes ("InnoSolv GmbH"). | Step 1 |
| O3 | The opening paragraph names the technologies the posting asks for that also appear in the Primary CV, e.g. "Your focus on Python, TypeScript and Claude Code matches the work I do every day". Technology names are language-neutral, so this works on German postings. | Steps 3, 4 |
| O4 | The built-in letter stays English only. Where a prefilled value is in the posting's language (e.g. a German role title), the owner edits it to English before generating; the field shows a hint when the value looks German. A hint, not a block. No German letters. | Step 6 |

### The owner's answers to section 6 (2026-11-17)

These override the recommendations below wherever they differ.

| # | Answer | Overrides |
|---|---|---|
| A1 | The opening uses the default wording "Your focus on X matches my experience.", kept in one constant (`TECHNOLOGY_CLAIM`). | R6 confirmed; section 6 item 1 resolved. |
| A2 | The first-two-lines layout applies **always**, not only with a confirming signal. If the first non-empty line matches today's "Role at Company" rule, that rule applies as today. Otherwise the first non-empty line is the company and the second non-empty line is the role; each value must still pass `plain_value`, or that field stays empty. The confirming signals (legal form, " · " line, "About the job") are dropped. Today's tests for postings that start with only a title must still describe sensible behaviour; an expectation that must change is changed and listed. | R11 (d) dropped; section 6 item 4 resolved. See "Reading of A2" below. |
| A3 | Technologies appear only in "What went into this document". Not in the panel; OpenCode unchanged (`documents.v3`). | R8 and R10 confirmed; section 6 item 5 resolved. |
| A4 | Technology names from the built-in list become an allowed wording source; ADR 0011 is amended as step 7 says. | Section 6 item 2 resolved. |
| A5 | Gender-marker stripping and the German hint work as planned. | R14, R16 confirmed; section 6 item 3 accepted. |
| A6 | The `GERMAN_STOPWORDS` "fur"/"uber" bug stays out of scope. | Section 6 item 6. |

**Reading of A2 (implementor's interpretation).** Only the confirming signal (R11 (d)) is dropped. The shape checks of R11 (b) and (c) stay, because they are what tells "Company\nRole" apart from "Title\nHeading:" or "Title\nOne sentence of prose." and so keep today's title-only postings sensible: line 1 has at most 8 words, does not end with `.` `:` `!` `?` and is not a `known_heading`; line 2 exists, is at most `ROLE_MAX` characters, does not end with `:` or `.`, is not a `known_heading` and contains no " · ". When the shapes hold, line 1 is the name and line 2 the role, each kept only if it passes `plain_value` (no fallback to an "About {X}" heading or a leading sentence name for that field). When they do not hold, today's `title_line(line 1)` rule and name precedence apply unchanged. Consequence: `"Senior Engineer\nRemote\n\nWe build …"` now reads as company "Senior Engineer" and role "Remote", which is what A2 asks for.

### Open points: recommendations made in this plan

The owner has not decided these; each is the smallest choice that satisfies O1-O4. The implementor follows the "Recommendation" column unless the owner says otherwise. Items marked **owner's call** change a recorded rule or the owner's own example and must be confirmed before the step that uses them.

| # | Question | Recommendation | Reason | Step |
|---|---|---|---|---|
| R1 | How are technologies recognised? | A curated built-in list (about 60 entries: languages, frameworks, databases, cloud and DevOps tools, AI tools) with one display name and a few lowercase aliases each, matched as whole terms in both the posting and the Primary CV. No CV-derived term extraction. | A curated list cannot turn "APIs", "Datenbanken", "KI" or "CRM" into hits, needs no dictionary or model, and gives a stable display spelling. | 3 |
| R2 | Case and spelling variants; "Claude Code" vs "Claude". | ASCII case-insensitive; aliases map variants to one display name (Typescript→TypeScript, Postgres→PostgreSQL, NodeJS→Node.js, K8s→Kubernetes, Golang→Go). Longest match first, and a matched span is consumed, so "Claude Code" never also counts as "Claude". A few entries that are ordinary English words (Swift, Spring, Rails, Flask, Spark) match only with their capitalised spelling; single letters ("C", "R") and the bare word "Go" are not in the list. | Consumption makes "Claude, Claude Code" in the posting and "Claude Code" in the CV yield exactly one match; case rules stop "spring", "go" and "c" from matching prose. | 3 |
| R3 | Which posting text is searched? | The requirement sentences `filter::prepare(posting)` selects, the same function the direct path already uses for requirements, on both the saved and the direct path. Not the report criteria. | "Asks for" means requirements, not the company story ("97 % davon haben wir mit Claude gebaut"), and one rule for both paths keeps saved and direct letters identical for the same posting. | 3 |
| R4 | Which CV text is searched? | The whole Primary CV Markdown, including the skills section. | A technology listed only under Skills is still in the CV; the letter claims only that the CV covers it (R6). | 3 |
| R5 | How many, in what order? | At most 3, in order of first appearance in the selected posting text (ties cannot occur). | Three names keep the sentence short and within budget; posting order puts the employer's own emphasis first. | 3 |
| R6 | Wording for 1, 2, 3+ matches. **Owner's call.** | One fixed pattern, appended as a second sentence to the opening paragraph: 1 → "Your focus on Python matches my experience.", 2 → "Your focus on Python and TypeScript matches my experience.", 3 or more → "Your focus on Python, TypeScript and Claude Code matches my experience." (first three only, no Oxford comma). The tail is one constant, `TECHNOLOGY_CLAIM`, so the owner's own "matches the work I do every day" is a one-line change. | ADR 0011 says "nothing about the applicant is invented". "Matches my experience" is supported by the CV naming each technology; "the work I do every day" asserts current daily use that the CV may not show (a technology from a 2015 project). See section 6, item 1. | 4 |
| R7 | Fallback when none match. | No technology sentence; the opening is exactly today's. | Keeps the v1/v2 neutral letter byte-identical (the existing test `neutral_letter_is_byte_identical_to_v1` keeps passing unchanged). | 4 |
| R8 | Shown and editable in the document panel? **Owner's call.** | Not in the panel. The letter's technologies are derived at generation time and listed in "What went into this document". | They come from two sources the user already controls (the posting and the Primary CV), so they need no confirmation like the Company Description does. Showing them before generation needs a new native command that reads the Primary CV from the panel, plus a new `CompanyContext` field, validation and UI: roughly three more steps. Section 5 sketches that extension if the owner wants it. | — |
| R9 | In "What went into this document"? | Yes: `LetterEvidence` gains `technologies: Vec<String>` (always serialised, possibly empty); `parseExplanation` treats a missing or malformed field as an empty list. Explanation `version` stays 1. | Additive and optional, so explanations recorded before this change still parse and render. | 4, 5 |
| R10 | Does OpenCode receive them? | No. `documents.v3` and its prompt stay unchanged. | OpenCode already receives the posting and the Primary CV and can see the overlap itself; adding data without a matching instruction would not change its letters, and changing its instructions is a separate decision. Recorded in ADR 0011 as a known difference between the generators. | — |
| R11 | Telling the LinkedIn layout from a posting that starts with its title or with prose. | **Changed by A2: (d) is dropped; (a)-(c) stay.** Use the LinkedIn layout only when all hold: (a) the first two non-empty lines exist; (b) line 1 has no "Role at Company" split, passes `plain_value(_, NAME_MAX)`, has at most 8 words, does not end with `.` `:` `!` `?`, and is not a `known_heading`; (c) line 2 passes the existing `title_line` guards (at most `ROLE_MAX`, not ending with `:` or `.`, not a heading) and contains no " · "; (d) a confirming signal: line 1 ends with a legal form (GmbH, AG, SE, KG, OHG, UG, e.V., Ltd, Ltd., Limited, Inc, Inc., LLC, PLC, plc, S.A., B.V., N.V., S.r.l., Oy, AB, ApS, A/S; with or without "& Co. KG" before it) **or** one of the first 8 non-empty lines contains " · " (LinkedIn's location · age · applicants line) **or** is exactly "About the job". Otherwise today's `title_line(line 1)` applies unchanged. | Without (d), a posting that starts "Senior Engineer" then "Remote" would yield company "Senior Engineer". Both InnoSolv signals hold (legal form and the " · " line). | 1 |
| R12 | Blank lines and noise after line 2. | Blank lines are skipped when picking lines 1 and 2. Nothing after line 2 is read by the layout rule, so location, "18 hours ago", applicant counts, salary, "On-site", "Premium" lines can never become a field. | The layout rule reads exactly two lines; noise is then irrelevant instead of filtered. | 1 |
| R13 | Name precedence. | In the LinkedIn layout, line 1 wins over an "About {X}" heading and over `leading_name`. In the fallback layout, today's precedence is unchanged. | Line 1 is the name exactly as the employer shows it (O2); an "About {X}" heading may drop the legal form. | 1 |
| R14 | Gender markers in the role. | Strip them from the role prefill in both layouts: a parenthesised group whose content, lowercased with spaces removed, is either 2-4 parts joined by `/` with each part one of `m w f d x div divers` (covers m/w/d, w/m/d, m/f/d, f/m/x, m/w/div …), or one of `all genders`, `alle geschlechter`, `gn`, `gn*`, `*`, `x`. Also a trailing ` - m/w/d` or ` – m/w/d` written without parentheses. Collapse the double space left behind and trim. The company name is never altered. | The owner leans to stripping; the marker is never part of an English job title, and a fixed rule needs no regex crate. | 2 |
| R15 | Rest of the role (" – KI / Automationen / interne Tools"). | Keep it as written. | O1 says prefilled and editable; guessing which part of a title is a subtitle would remove words the owner might want. The German hint (R16) prompts the edit. | — |
| R16 | The German-looking hint. | A pure frontend function `looksGerman(value)`, applied to the Role and "What the company does" fields, not to Company (O2; "GmbH" would always trigger it). True when the value contains ä ö ü ß (either case), or a whole word from a short list of German function words (`und`, `für`, `mit`, `der`, `die`, `das`, `im`, `bei`, `oder`, `zur`, `zum`), or a word containing a German job-title stem (`entwickler`, `ingenieur`, `leiter`, `berater`, `mitarbeiter`, `sachbearbeiter`, `referent`, `kaufmann`, `kauffrau`, `fachinformatiker`, `informatiker`, `techniker`, `werkstudent`, `praktikant`, `betreuer`, `verkäufer`, `fachkraft`, `automationen`), or a remaining gender marker. Shown as a helper line under the field: "This looks German. The built-in letter is English only, so edit it to English before generating." Not `aria-invalid`, never added to `companyProblems`, never disables Generate. | No dictionary dependency; false positives cost one ignorable line of text; it reacts to every edit because it runs in the panel. | 6 |
| R17 | The one-page budget. | `LETTER_CHARACTER_BUDGET` stays 2,200. The technology sentence is part of the opening, which is never dropped; the existing loop drops requirement lines while more than one CV line is quoted. Add a test that a letter at the budget with three long technology names still drops lines and stays at or under 2,200. Update `scripts/check-cv-pdf.py`'s longest-form fixture to include a three-name technology sentence and re-run the print check. | The budget is a character count and the fixture is padded to exactly 2,200, so the total does not change; but the opening paragraph gets longer and line wrapping changes, and the check is cheap. | 4, 7 |
| R18 | Prompt version. | `documents.algorithm.v3`; the built-in prompt record gains `"technologies": [...]`. `failure_prompt` is unchanged (no letter was composed). | The letter's wording changed; ADR 0003 asks that a Run's provenance identifies its prompt contract. | 4 |
| R19 | Where the fixture lives. | `src-tauri/src/fixtures/innosolv-linkedin-posting.txt`, loaded with `include_str!` in the `company` and `documents` tests, with one `.gitattributes` line `src-tauri/src/fixtures/*.txt text eol=lf`. | Both modules need it verbatim; a file avoids two 70-line string literals, and the LF rule keeps tests byte-stable on Windows checkouts. | 1 |
| R20 | Where the matcher lives. | A new submodule `src-tauri/src/documents/technologies.rs` (declared `mod technologies;` in `documents.rs`), following the `evaluation.rs` + `evaluation/filter.rs` pattern **[V]**. | `documents.rs` is 2,556 lines **[V]**; a pure module with its own tests is easier to review and to extend with list entries. | 3 |

---

## 2. Design summary

### 2.1 Company and role from the posting (native, `company.rs`)

`from_posting` today takes the first non-empty line and passes it to `title_line` (`company.rs:80-85`, `192-212` **[V]**). It gains a layout check before that:

```text
lines = first 8 non-empty trimmed lines, with leading '#'/'*' and trailing '*' stripped
if linkedin_layout(lines):          # R11 (a)-(c) only, see A2
    name = lines[0]                 # exactly as written (O2)
    role = strip_gender(lines[1])   # R14
else:
    title = title_line(lines[0])    # today's rule
    role  = title.role.map(strip_gender)
    name  = today's precedence: About-heading name, title.name, leading_name
```

`Suggestion`'s shape does not change, so `suggest_company_context`, the panel's `parseSuggestion` and the IPC contract stay as they are **[V: `DocumentAuthoring.tsx:60-63`, `main.rs:563`]**. The focus, `source_text`, `german_section` and website candidates are computed exactly as today.

For the InnoSolv posting this yields name `InnoSolv GmbH` and role `Softwareentwickler – KI / Automationen / interne Tools`. Today it yields name `None` and role `InnoSolv GmbH` (line 1 has no " at ", so `title_line` returns the whole line as the role **[V by reading `title_line`]**).

### 2.2 Matched Technologies (native, new `documents/technologies.rs`)

```rust
pub(crate) struct Technology { name: &'static str, aliases: &'static [&'static str], exact_case: bool }
pub(crate) const TECHNOLOGIES: &[Technology] = &[ /* about 60 entries */ ];

/// Technologies named in `text`, each once, in order of first appearance.
pub(crate) fn mentioned(text: &str) -> Vec<&'static str>;

/// Up to `limit` technologies the posting names that the CV also names,
/// in posting order.
pub(crate) fn matched(posting_text: &str, cv_text: &str, limit: usize) -> Vec<&'static str>;
```

Matching rules (R1, R2):

- The text is ASCII-lowercased with `to_ascii_lowercase`, which keeps byte offsets identical to the original, so `exact_case` entries are checked against the same span of the original text.
- All aliases of all entries are tried longest first at each position; a match needs a boundary on both sides. A boundary is the text start or end, or a character that is not alphanumeric and not one of `+ #` (so "C++" and "C#" stay whole, while "TypeScript-Kenntnisse", "(Python)", "Python," and "Node.js." all match). A trailing `.` after an alias that does not itself end in `.` is a boundary.
- A matched span is consumed; scanning continues after it.
- German compounds without a hyphen ("Pythonentwicklung") do not match. That is accepted.

Starting list (the implementor may add entries, never generic words). Display name first, aliases in brackets, `*` = exact case only:

- Languages: Python, TypeScript [typescript], JavaScript [javascript], Java, Kotlin, Rust, C++ [c++], C# [c#, csharp], Go [golang], Ruby, PHP, Swift*, Scala, SQL, Bash, PowerShell, Dart, Elixir, Haskell. (Go is listed with the alias `golang` only; the bare word "go" is never matched.)
- Web and frameworks: React [react, reactjs, react.js], Angular, Vue [vue, vue.js, vuejs], Svelte, Next.js [next.js, nextjs], Node.js [node.js, nodejs], Django, Flask*, FastAPI, Spring Boot [spring boot], Spring*, .NET [.net, dotnet], Rails* [ruby on rails], Laravel, Tauri, Tailwind CSS [tailwind, tailwindcss], GraphQL.
- Data: PostgreSQL [postgresql, postgres], MySQL, SQLite, MongoDB, Redis, Elasticsearch, Kafka, Apache Spark*/Spark*, Snowflake, dbt, Airflow, pandas.
- Cloud and DevOps: AWS, Azure, Google Cloud [gcp, google cloud], Docker, Kubernetes [kubernetes, k8s], Terraform, Ansible, Jenkins, GitHub Actions, GitLab CI, Git, Linux.
- AI tools: Claude Code [claude code], Claude, MCP, OpenAI, LangChain, PyTorch, TensorFlow, scikit-learn.

Deliberately not in the list, each covered by a negative test: API(s), REST, Datenbank(en), database(s), KI, AI, ML, CRM, ERP, Dashboard(s), Automation(en), cloud, frontend, backend, Excel, Chrome, Apple.

### 2.3 The opening (native, `documents.rs`)

`compose_cover_letter` (`documents.rs:1371` **[V]**) takes one more argument, `technologies: &[&str]`, computed once in `compose` from `filter::prepare(request.posting)` selected sentences joined with `\n` and the Primary CV text (R3, R4). Only when the letter is requested; the CV document does not use them.

```text
technology_sentence(&[])                   -> None
technology_sentence(&["Python"])           -> "Your focus on Python matches my experience."
technology_sentence(&["Python","TypeScript"]) -> "Your focus on Python and TypeScript matches my experience."
technology_sentence(&[a, b, c])            -> "Your focus on a, b and c matches my experience."
```

The opening paragraph becomes `"{today's opening} {technology_sentence}"` when there is one, otherwise exactly today's opening. Nothing else in `render_letter` changes, so all three letter forms (`company_match`, `company`, `neutral`) get the sentence the same way. With the InnoSolv posting, company "InnoSolv GmbH", role edited to "Software Developer – AI, Automation and Internal Tools" and a CV naming Python, TypeScript and Claude Code:

```text
I am applying for the Software Developer – AI, Automation and Internal Tools position at InnoSolv GmbH. Your focus on Python, TypeScript and Claude Code matches my experience.
```

The technology names are a fourth wording source of the built-in letter (curated display names from jobFinder's list, included only when both the posting and the CV contain them). ADR 0011 is amended in step 7.

### 2.4 Explanation

`LetterEvidence` gains `technologies: Vec<String>` (`documents.rs:58` **[V]**). The frontend's `CoverLetter` type gains `technologies: string[]`, parsed leniently (missing or not an array of strings → `[]`), and the cover-letter part of "What went into this document" shows "Technologies in the opening (named in the posting and in your CV): Python, TypeScript, Claude Code" when the list is not empty. OpenCode explanations are unchanged (they carry no `coverLetter` **[V: `frozen_documents.rs` OpenCode `Explanation`]**).

### 2.5 German hint (frontend)

`looksGerman` (R16) is an exported pure function in `src/DocumentAuthoring.tsx`. The Role and "What the company does" inputs each render `<p className="helper" id="{companyId}-{field}-german">…</p>` under the field when it returns true for the current value, referenced from the input's `aria-describedby` (alongside any error id). The existing line "The built-in letter is English only." shown when `germanSection` is true (`DocumentAuthoring.tsx:403` **[V]**) stays.

---

## 3. Environment and standard checks

Phase 0 of the previous plan is done (ADR 0011 exists, the algorithm compiles, E4 recipe proven) **[V: `docs/adr/0011-…` exists; `documents.rs` is compiled with tests]**. No new environment work.

Standard checks used throughout this plan:

```powershell
npm run typecheck
npx vitest run
cargo test --manifest-path src-tauri/Cargo.toml -j 2
```

**E4. A disposable local PostgreSQL for the storage tests.** Steps marked "needs E4" change values that the PostgreSQL-backed operation tests assert (`operation_tests.rs:3621-3673, 3935` assert `documents.algorithm.v2` **[V]**). Without `JOBFINDER_TEST_DATABASE_URL` those tests print `SKIP` and pass without running. Verify, in every step marked "needs E4":

```powershell
cargo test --manifest-path src-tauri/Cargo.toml -j 2 -- --nocapture 2>&1 | Select-String "SKIP"
```

The command must print nothing.

Recipe that worked on the owner's machine (2026-11-16): PostgreSQL 17 binaries are installed under `C:\Program Files\PostgreSQL\17\bin`. Do not use the installed `postgresql-x64-17` service (its administrator credentials are not known to agents) and do not change services; start a throwaway cluster as the current user instead. Password authentication is required: the provisioning test checks that a wrong password is rejected, which fails under `trust`. The repository `.env` file is not needed and must not be read or edited for this.

```powershell
$bin = 'C:\Program Files\PostgreSQL\17\bin'
$dir = Join-Path $env:TEMP 'jobfinder-testdb'
$pw = [guid]::NewGuid().ToString('N')
Set-Content -NoNewline -Path "$dir-pw.txt" -Value $pw
& "$bin\initdb.exe" -D $dir -U jfadmin --auth=scram-sha-256 --pwfile="$dir-pw.txt" -E UTF8 --locale=C
Start-Process -WindowStyle Hidden "$bin\pg_ctl.exe" -ArgumentList "-D `"$dir`" -l `"$dir.log`" -o `"-p 54329 -c listen_addresses=127.0.0.1`" start"
$env:JOBFINDER_TEST_DATABASE_URL = "postgres://jfadmin:$pw@127.0.0.1:54329/postgres"
# When finished: & "$bin\pg_ctl.exe" -D $dir stop; Remove-Item -Recurse -Force $dir, "$dir-pw.txt", "$dir.log"
```

Start `pg_ctl` detached as shown: run directly from an agent shell it keeps the output handle open and the call does not return. With the database set, `cargo test` takes about 3.5 minutes instead of about 12 seconds.

No new dependencies are needed anywhere in this plan: the matcher, the layout rule, the gender-marker rule and the German hint are plain string code. No AI model and no network use are added.

---

## 4. Feature steps

Every step is one local commit on `algo_v2`, leaves the app building and the standard checks passing, and is written test-first: add the tests, see them fail for the expected reason, then implement. "Needs E4" means the `SKIP` check from section 3 must also print nothing.

### Step 1. Company and role from the first two lines (LinkedIn layout)

- Goal: O1 and O2 for the posting layout; the InnoSolv posting prefills "InnoSolv GmbH" and its role line.
- Files: new `src-tauri/src/fixtures/innosolv-linkedin-posting.txt` (section 7, verbatim, LF line endings, ending with one newline after the last line); `.gitattributes` (one line, R19); `src-tauri/src/company.rs`.
- Build: `fn linkedin_layout(lines: &[&str]) -> bool` per R11 (a)-(c) (A2 drops the legal-form list and the other signals), and the branch in `from_posting` per section 2.1. Reuse `crate::evaluation::filter::known_heading` and `plain_value`. Gender stripping is not part of this step: the role is line 2 as written.
- Tests (in `company.rs`'s test module):
  - The fixture: `name == Some("InnoSolv GmbH")`, `role == Some("Softwareentwickler (m/w/d) – KI / Automationen / interne Tools")` (step 2 changes this expectation). Also assert `focus == None` and record the actual `german_section` value as the expectation without changing its rule **[A: the fixture has no `company_heading` section — "About the job" is filtered by `NOT_A_COMPANY` — so focus is probably `None`; if it is not, assert what the existing rules produce and note it in the commit message]**.
  - Table of layout decisions (updated for A2: no confirming signal is needed): `"Contoso AG\n\nData Engineer\n\nBerlin · 2 days ago"` → name Contoso AG, role Data Engineer; `"Contoso\nData Engineer\nBerlin, Germany · 3 weeks ago · 12 applicants"` → layout; `"Contoso\nData Engineer\n\nAbout the job\n…"` → layout; `"Senior Engineer\nRemote\n\nWe build …"` → layout, name "Senior Engineer", role "Remote" (A2); `"Data Engineer at Contoso\nBerlin · 2 days ago"` → fallback ("at" split wins); `"Contoso GmbH\nWe are hiring.\n"` → fallback (line 2 ends with '.'); `"Contoso GmbH\nResponsibilities:"` → fallback (line 2 is a heading); `"Contoso GmbH\nBerlin · Remote · 2 days ago"` → fallback (line 2 contains " · ").
  - In the LinkedIn layout an "About Contoso" section does not override line 1: `"Contoso GmbH\nData Engineer\n\nAbout Contoso:\nContoso builds tools for retailers."` → name `Contoso GmbH`, focus still taken from the About section.
  - Existing tests in `company.rs`, including `title_line_rules` and `a_german_section_is_flagged_and_gives_no_phrase`, pass unchanged (their second non-empty line is a heading or ends with `:`, so they stay on the fallback path).
  - A2: no legal-form list and no signal check are built; `linkedin_layout` checks only the shapes in "Reading of A2" (section 1).
- Verify: `cargo test --manifest-path src-tauri/Cargo.toml -j 2 company::`; standard checks.

### Step 2. Gender markers are stripped from the role prefill

- Goal: R14; the InnoSolv role prefill becomes "Softwareentwickler – KI / Automationen / interne Tools".
- Files: `src-tauri/src/company.rs`.
- Build: `fn strip_gender(role: &str) -> String` per R14, applied to the role in both layouts after detection. If stripping leaves an empty string, the role is `None`.
- Tests:
  - Table: "Softwareentwickler (m/w/d)" → "Softwareentwickler"; "Data Engineer (f/m/x)" → "Data Engineer"; "Data Engineer (all genders)" → "Data Engineer"; "Data Engineer (m/w/div)" and "(w/m/d)", "(M/W/D)", "(m / w / d)", "(gn*)" stripped; "Data Engineer - m/w/d" → "Data Engineer"; "Engineer (Remote)" unchanged; "C++ Developer (f/m/x) – Embedded" → "C++ Developer – Embedded"; "(m/w/d)" alone → role `None`.
  - Update `a_german_section_is_flagged_and_gives_no_phrase`: the role expectation changes from `Some("Softwareentwickler (m/w/d)")` to `Some("Softwareentwickler")`. This is the only existing expectation that changes, deliberately (R14).
  - The step 1 fixture expectation changes to `Some("Softwareentwickler – KI / Automationen / interne Tools")`.
  - `main.rs`'s `suggest_company_context_command_validates_the_posting_and_needs_no_setup` passes unchanged **[A: it does not assert a gender-marked role]**.
- Verify: `cargo test --manifest-path src-tauri/Cargo.toml -j 2 company::`; standard checks.

### Step 3. The technology matcher

- Goal: R1-R5 as a pure, tested function; not yet used by the letter.
- Files: `src-tauri/src/documents.rs` (`mod technologies;` only), new `src-tauri/src/documents/technologies.rs`.
- Build: section 2.2. Mark `matched` `#[cfg_attr(not(test), allow(dead_code))]` until step 4 uses it, or add it in step 4's commit if the compiler warns; do not leave a crate-wide `allow`.
- Tests (in `technologies.rs`):
  - Fixture (`include_str!("../fixtures/innosolv-linkedin-posting.txt")`), posting side: `mentioned` over the `filter::prepare` selected text includes, in this order, `Python`, `TypeScript`, `Claude`, `Claude Code`, `MCP` **[A: that `prepare` selects the two "Dein Profil" sentences; if it does not, stop and report rather than switching to the whole posting]**; it does not include anything for "APIs", "Datenbanken", "KI", "CRM", "Dashboards", "Automationen", "Chrome-Extensions" or "Apple-Equipment".
  - `matched(innosolv_selected, cv, 3)` where the CV names Python, TypeScript, Claude Code and MCP → `["Python", "TypeScript", "Claude Code"]` (Claude is not matched: the CV's only "Claude" is inside "Claude Code").
  - Same with a CV naming only "claude code" in lower case → `["Claude Code"]`; a CV naming "Claude" alone and the posting naming "Claude Code" alone → `[]`.
  - Variants: "Typescript", "TYPESCRIPT" → TypeScript; "Postgres" → PostgreSQL; "NodeJS" and "Node.js." → Node.js; "k8s" → Kubernetes; "TypeScript-Kenntnisse" → TypeScript; "C++" and "C#" whole; "Pythonentwicklung" → nothing.
  - Exact-case entries: "Swift" matches, "swift delivery" does not; "Spring Boot" → Spring Boot (one match, not also Spring); "in spring" → nothing.
  - Negative list from section 2.2 matches nothing, in English and German spellings.
  - Order and limit: posting "Rust, Kotlin and Python" with a CV naming all three in another order, limit 3 → `["Rust", "Kotlin", "Python"]`; limit 2 → `["Rust", "Kotlin"]`. "Go" written alone matches nothing; "Golang" → Go.
  - Each technology is reported once even if repeated.
- Verify: `cargo test --manifest-path src-tauri/Cargo.toml -j 2 technologies::`; standard checks.

### Step 4. The opening names the Matched Technologies

- Goal: O3 in the built-in letter, R6, R7, R9 (native side), R17, R18.
- Files: `src-tauri/src/documents.rs`, `src-tauri/src/operation_tests.rs` (version strings), `src-tauri/src/frozen_documents.rs` only if a test there pins `LetterEvidence`'s JSON **[A]**.
- Build:
  - `PROMPT_VERSION = "documents.algorithm.v3"` (`documents.rs:14` **[V]**).
  - `const LETTER_TECHNOLOGIES: usize = 3;` and `const TECHNOLOGY_CLAIM: &str = "matches my experience";` (R6; owner's call).
  - In `compose`: when the cover letter is requested, `let selected = filter::prepare(request.posting).0` texts joined with `\n`; `let technologies = technologies::matched(&selected, primary_cv_text, LETTER_TECHNOLOGIES);`. Use the same Primary CV text the CV parser reads **[A: re-locate the variable in `compose`]**.
  - `technology_sentence(&[&str]) -> Option<String>` (section 2.3); `compose_cover_letter` appends it to the opening with one space.
  - `LetterEvidence { …, technologies: Vec<String> }`.
  - `build_prompt` adds `"technologies": [...]` (the same list; empty array when the letter was not requested or none matched). `failure_prompt` unchanged.
- Tests (`documents.rs` tests, test-first):
  - `technology_sentence` for 0, 1, 2, 3 and 4 names (4 → first three).
  - `neutral_letter_is_byte_identical_to_v1` passes unchanged (its posting and CV share no listed technology **[A: check its fixture; if they share one, give that test an empty technology list rather than editing its expected bytes]**).
  - InnoSolv fixture end to end through `compose` on the direct path with a small English CV naming Python, TypeScript, Claude Code and MCP, company "InnoSolv GmbH", role "Software Developer": the letter's second paragraph is exactly "I am applying for the Software Developer position at InnoSolv GmbH. Your focus on Python, TypeScript and Claude Code matches my experience."; `letter.technologies == ["Python", "TypeScript", "Claude Code"]`.
  - The saved path gives the same technologies for the same posting (the report criteria are not used for them).
  - Budget: extend `long_letters_drop_the_lowest_ranked_requirement_lines` or add a sibling whose posting and CV share three long names (e.g. "Spring Boot", "GitHub Actions", "Elasticsearch"): the letter is at most `LETTER_CHARACTER_BUDGET` characters and `dropped` is one higher than without the technologies.
  - Provenance: `build_prompt` JSON has `"version": "documents.algorithm.v3"` and the `technologies` array; `prompts_record_the_confirmed_company_details` updated only for the version string.
  - CV-only generation: `letter` is `None` and the prompt's `technologies` is `[]`.
  - `operation_tests.rs`: replace `documents.algorithm.v2` with `documents.algorithm.v3` at the five places listed in section 3 (needs E4).
- Verify: `cargo test --manifest-path src-tauri/Cargo.toml -j 2 documents::`; standard checks; needs E4.

### Step 5. "What went into this document" lists the technologies

- Goal: R9, frontend side.
- Files: `src/DocumentExplanation.tsx`, `src/DocumentExplanation.test.tsx`.
- Build: `CoverLetter` gains `technologies: string[]`; `parseCoverLetter` reads `fields.technologies` leniently (array of non-empty strings, otherwise `[]`); the cover-letter part renders the line from section 2.4 above the quoted CV lines when the list is not empty.
- Tests: an explanation with `technologies: ["Python","TypeScript","Claude Code"]` renders "Python, TypeScript, Claude Code"; an explanation without the field (recorded before this change) parses and renders exactly as today; a malformed field (`"Python"`, `[1]`) is treated as empty and the rest still renders.
- Verify: standard checks.

### Step 6. The German hint on Role and "What the company does"

- Goal: O4, R16.
- Files: `src/DocumentAuthoring.tsx`, `src/DocumentAuthoring.test.tsx`.
- Build: section 2.5.
- Tests:
  - `looksGerman` table: true for "Softwareentwickler – KI / Automationen / interne Tools", "Softwareentwickler (m/w/d)", "Fachinformatiker für Anwendungsentwicklung", "Projektleiter IT", "Werkstudent Data Science", "entwickelt Software für Gebäudedienstleister"; false for "Software Developer", "Data Engineer – AI and Automation", "Senior Engineer (Remote)", "builds analytics for retailers", "Product Manager", "".
  - Panel: with a mocked `suggest_company_context` returning role "Softwareentwickler – KI / Automationen / interne Tools", the hint is shown under Role, the Role input's `aria-describedby` references it, and Generate cover letter stays enabled; after typing "Software Developer" the hint disappears. The Company field never shows it ("InnoSolv GmbH").
  - Existing panel tests pass unchanged.
- Verify: standard checks.

### Step 7. Documentation, print check, full verification

- Goal: records match the product; the one-page check covers the longer opening.
- Files: `docs/adr/0011-built-in-default-document-generator.md`, `CONTEXT.md`, `README.md`, `scripts/check-cv-pdf.py`.
- Build:
  - ADR 0011 (amend in place, as the previous feature did): the built-in cover letter has four wording sources; the fourth is the display names of Matched Technologies from jobFinder's curated list, included only when both the posting's requirement sentences and the Primary CV name them, in one fixed English sentence in the opening. State the exact claim the sentence makes (R6, as the owner decides it). The provenance line becomes `promptVersion=documents.algorithm.v3` (`.v2` added company details, `.v1` was the first). Company and role prefill: the first-two-lines layout (A2: no confirming signal, only the shape checks), today's rule as fallback, gender markers stripped from the role, the company name kept as written. The German hint is advisory. OpenCode does not receive Matched Technologies (R10) and stays on `documents.v3`.
  - `CONTEXT.md`: add **Matched Technology** in the existing glossary format: "A technology from jobFinder's built-in list that both the posting's requirements and the Primary CV name. The built-in cover letter names up to three in its opening. _Avoid_: Skill, keyword, tag".
  - `README.md`: the paragraph at line 63 (wording sources), the company-details paragraph at line 72 (the two posting layouts, gender markers, the German hint), the explanation paragraph at line 89 (technologies), and the provenance line at line 196 (`documents.algorithm.v3`) **[V: line numbers at `b3c832b`]**.
  - `scripts/check-cv-pdf.py`: in `budget_letter`'s `paragraphs`, the opening becomes `f"I am applying for the {role} position at {company}. Your focus on Spring Boot, GitHub Actions and Elasticsearch matches my experience."` (the tail must equal `TECHNOLOGY_CLAIM`), so the padded fixture still totals exactly 2,200 characters and mirrors `render_letter`. If the letter no longer fits one page, lower `LETTER_CHARACTER_BUDGET` in `documents.rs`, its tests and the script together; never relax the assertion.
- Verify, all of:

```powershell
npm test
npm run build
cargo test --manifest-path src-tauri/Cargo.toml -j 2
cargo test --manifest-path src-tauri/Cargo.toml -j 2 -- --nocapture 2>&1 | Select-String "SKIP"
npm run tauri -- build --debug --no-bundle
npm run desktop:smoke
npm run release:smoke
python scripts/check-cv-pdf.py --browser "C:\Program Files\Google\Chrome\Application\chrome.exe"
npm run design:check
```

Then a manual check in the debug build: paste the section 7 posting into the direct-draft panel; Company shows "InnoSolv GmbH", Role shows "Softwareentwickler – KI / Automationen / interne Tools" with the German hint; edit Role to English, generate a built-in cover letter; its opening names the technologies the Primary CV shares with the posting, and "What went into this document" lists them.

---

## 5. If the owner wants the technologies editable in the panel (not planned, R8)

Three extra steps, after step 4: (a) a native command `suggest_letter_technologies(posting)` that reads the authorized Primary CV the way generation does and returns `matched(...)` (needs the Career Materials authorization checks of the generate commands **[A]**); (b) `CompanyContext.technologies: Option<Vec<String>>` with validation (each entry must be a display name from the curated list, at most 3, no duplicates; `deny_unknown_fields` already rejects unknown fields **[V: `storage.rs:89`]**), used instead of the derived list when present, and recorded in the Run; (c) a chip list in the panel with remove buttons, prefilled from (a). OpenCode would then get one more line in the company-details block and `documents.v4`. This roughly doubles the change and adds a CV read outside generation, which is why it is not recommended now.

---

## 6. Findings that contradict the owner's decisions or need their call

1. **"Matches the work I do every day" (O3's example) conflicts with ADR 0011.** ADR 0011 says claims about the applicant come only from verbatim CV lines and "nothing about the applicant is invented" **[V: ADR 0011 line 5]**. A technology named in the CV supports "matches my experience"; it does not support "I do every day" (the CV may list it under a past job). The plan defaults to "matches my experience" behind one constant. The owner either accepts that wording or keeps theirs, in which case step 7's ADR amendment must state that this one fixed claim is allowed.
2. **Technology names are a new wording source.** Even with neutral wording, the letter now contains words that are not a verbatim CV line, the confirmed Company Description, or a fixed pattern. They are copied from a curated list and appear in both sources, which keeps to the spirit of ADR 0011, but the ADR needs the amendment in step 7. Needs the owner's agreement to the amendment.
3. **Stripping gender markers changes one existing test.** `a_german_section_is_flagged_and_gives_no_phrase` (`company.rs:436`) asserts role `Some("Softwareentwickler (m/w/d)")` **[V]**; step 2 changes it to `Some("Softwareentwickler")`. Intended (R14), but it is a deliberate change of recorded behaviour.
4. **Resolved by A2: no confirming signal.** **The LinkedIn layout needs a confirming signal (R11).** A posting that is only "Company\nRole\n\nDescription…" with no legal form, no " · " line and no "About the job" still uses today's rule (role = company name). O1 says "line 1 = company, line 2 = role"; applying that without a signal would misread every posting that starts with its title followed by a short line. The owner may prefer the unconditional rule; it is a one-line change in `linkedin_layout`.
5. **Not in the panel, and OpenCode unchanged (R8, R10).** If the owner expects to see or edit the technologies before generating, or expects OpenCode letters to name them, section 5 applies.
6. **Minor existing bug, not fixed here.** `GERMAN_STOPWORDS` in `documents.rs:290` contains the ASCII-folded forms "fur" and "uber", which never match "für" and "über" because `language` does not fold umlauts **[V by reading]**. It only weakens German detection of CVs and company sections. Recommended as a separate GitHub issue (`needs-triage`), not part of this plan.

---

## 7. Test fixture: the InnoSolv GmbH posting (verbatim)

Saved as `src-tauri/src/fixtures/innosolv-linkedin-posting.txt` in step 1. Public posting; nothing is anonymised. It contains U+2013 (en dash), U+00B7 (middle dot), U+20AC (euro sign) and German umlauts; keep the file UTF-8 without a BOM.

````text
InnoSolv GmbH


Softwareentwickler (m/w/d) – KI / Automationen / interne Tools

Munich, Bavaria, Germany · 18 hours ago · 47 applicants

No response insights available yet

4,000 EUR/month - 6,000 EUR/month
On-site
Full-time
Take the next step in your job search
Get AI-powered advice on this job and more exclusive features with Premium. Restart Premium for €0

Practice an interview

Application status
Application submitted

3 minutes ago

Go to company site 

About the job
Das erwartet dichDu baust lieber Systeme, als nur User zu sein?InnoSolv ist ein schnell wachsendes Unternehmen mit einer jungen Geschäftsführung. Wir helfen Gebäudedienstleistern im DACH-Raum, neue Mitarbeiter und Aufträge zu gewinnen. Mehr als 110 Betriebe arbeiten schon mit uns.Vieles bei uns läuft auf selbstgebauten Systemen: ein Kundenportal, ein Finanztool, Chrome-Extensions und viele Automationen. Dazu kommen Projekte für unsere Kunden. 97 % davon haben wir mit Claude gebaut. Jetzt suchen wir jemanden, der das professionell übernimmt, weiterentwickelt und Neues baut.Deine Aufgaben
Du entwickelst unser Kundenportal und unsere internen Tools weiter.

Du baust Dashboards, Automationen und Schnittstellen (CRM, Buchhaltung, Kalender, Werbekonten).

Du bringst eigene Ideen ein und behältst neue KI-Tools und Funktionen im Blick.

Du setzt unsere Ziele und Prioritäten sauber um und dokumentierst, was du baust.

Du hältst unsere Systeme stabil, sicher und datenschutzkonform.


Dein Profil
Ausbildung als Fachinformatiker (m/w/d) für Anwendungsentwicklung oder Studium in Informatik, Wirtschaftsinformatik oder Ähnlichem.

Du programmierst sicher, idealerweise in Python oder TypeScript, und kennst dich mit APIs und Datenbanken aus.

Du baust sicher mit KI, idealerweise mit Claude, Claude Code oder MCP.

Du arbeitest selbstständig, bist neugierig und erklärst Technik verständlich.

Sehr gute Deutschkenntnisse (C1 oder höher).


Unsere Werte
110 % statt Halbgas

Ehrliche Kommunikation

Integrität

Neugier

Teamgeist

Unternehmergeist


Was wir bieten
Vergütung: 4.000 bis 6.000 € brutto, je nach Erfahrung, plus Projektboni

Homeoffice: nach der Probezeit

Kurze Wege: direkter Draht zur Geschäftsführung

Ausstattung & Extras: Apple-Equipment, Wellpass-Zuschuss, Teamevents und Workations

Sicherheit: 30 Tage Urlaub, unbefristeter Vertrag


Klingt nach dir?Schick uns deinen Lebenslauf und einen Link zu etwas, das du gebaut hast (GitHub, Demo oder Screenshots). Ein Anschreiben brauchst du nicht. ;)
````

---

## 8. Verified and assumed

Verified **[V]** in this planning session:

- `from_posting` takes the first non-empty line through `title_line`; name precedence is About-heading, title-line name, `leading_name` (`company.rs:73-96`).
- `title_line` rejects lines over `ROLE_MAX`, ending with ':' or that are a known heading; it splits on the last " at " before an uppercase letter or digit; a line ending with '.' has no role (`company.rs:192-212`). For "InnoSolv GmbH" it returns role "InnoSolv GmbH" and no name.
- `NOT_A_COMPANY` contains "the job", so "About the job" yields no name (`company.rs:40-46`).
- `known_heading` covers context, qualification and responsibility headings plus "the role", "about the role", "das erwartet dich", "das erwartet sie" (`filter.rs:181-189`).
- `plain_value` and `plain_focus` are the authoritative checks used by `validate_company_context` (`storage.rs:106-160`); `CompanyContext` has `deny_unknown_fields` (`storage.rs:89`).
- `compose_cover_letter` renders the opening as its own paragraph and drops the lowest-ranked requirement lines while over 2,200 characters and more than one CV line is quoted (`documents.rs:1371-1431` in the current file).
- `requirements_from_posting` uses `filter::prepare(posting)` (`documents.rs:705`); `frozen_documents.rs` passes `inputs.posting` to `documents::Request` on both paths.
- `PROMPT_VERSION` is `documents.algorithm.v2` (`documents.rs:14`); `operation_tests.rs` asserts it at lines 3621, 3627, 3668, 3673 and 3935; README line 196 and ADR 0011 line 9 name it.
- OpenCode's company block is built by `push_company_details` (`opencode.rs:1196`), version `documents.v3` (`opencode.rs:17`).
- `parseExplanation` accepts version 1 only and parses each part leniently (`DocumentExplanation.tsx:39-43`).
- The panel shows "The built-in letter is English only." when `germanSection` is true (`DocumentAuthoring.tsx:403`); `companyProblems` blocks Generate for invalid values (`DocumentAuthoring.tsx:145, 264`).
- `scripts/check-cv-pdf.py` mirrors `render_letter` in `budget_letter` and pads the letter to exactly `LETTER_CHARACTER_BUDGET` (lines 16-59).
- No `regex` dependency is needed or present for these rules; no `include_str!` fixture exists yet in `src-tauri/src`; `.gitattributes` has one rule (migrations, `eol=lf`).

Assumed **[A]**, check before relying on it:

- `filter::prepare` selects the two "Dein Profil" sentences of the InnoSolv posting (heading "Dein Profil" is a `qualification_heading`; the sentences are not boilerplate). Step 3 stops if not.
- The InnoSolv fixture yields `focus == None`; step 1 records the actual `german_section`.
- The posting text of `neutral_letter_is_byte_identical_to_v1` shares no technology with its CV.
- `main.rs`'s suggestion command test does not assert a gender-marked role.
- Where `compose` holds the Primary CV text; whether any `frozen_documents.rs` test pins the `LetterEvidence` JSON.
- That three long technology names in the opening still let the budget letter fit one A4 page (step 7 re-runs the print check).
