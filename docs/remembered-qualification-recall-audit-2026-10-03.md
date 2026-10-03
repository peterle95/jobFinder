# Remembered Qualification recall audit — 2026-10-02/03

The audited v3 reports had **18 unknown Criteria and no remembered resolutions**. Read-only v4 replays using qualifications retained from before the original Runs reduced those unknowns to **4**, resolving ordinary communication, pure CSS, cross-language ownership/pragmatism, and the English technical-communication compound. The four remaining unknowns concern React Native, native-module integration, Kubernetes, and e-commerce-industry experience; their exact answers were saved after the original Run.

## Scope and evidence boundary

- Baseline: the latest 20 Evaluations, 22 structured-decision Runs, before this investigation wrote any new Evaluation or Run.
- Current saved qualifications at baseline: **248 = 196 Have + 33 Have not + 19 Partially have**.
- Read through `Store` → `CommandStore` → storage/Jev boundaries. Read sealed original reports, not later reports recalculated from Confirmations.
- Signals below contain requirement/saved-statement excerpts, IDs, verdicts, confidences, counts and timings. Career text, source paths, full postings, credentials and complete provider/profile payloads are withheld.
- v2 had 18 completed Runs; v3 had 3 completed Runs (146, 148, 150) and one failed classification-only Run (145). Old-version reports are not evidence of v4 behavior.

Historical request/profile snapshots were not saved. For v3, the current qualifications whose timestamps precede a Run have exactly the count recoverable from its discovery probability keys: Run 146 **226/226**, Run 148 **236/236**, Run 150 **242/242**. ID mappings below are therefore **timestamp/count reconstructions**, not certified historical snapshots: past deletes or overwritten verdicts/statements cannot be ruled out. v2 mappings are unrecoverable. v4 saves the exact offered `qualification_profile` mapping for future audits.

## Baseline counts

| Sealed report version | Meets | Partial | Unknown | Remembered-source Criteria |
| --- | ---: | ---: | ---: | ---: |
| evaluation.jev.v2 | 21 | 25 | 101 | 1 |
| evaluation.jev.v3 | 0 | 6 | 18 | 0 |

| Unknown category | v2 | v3 |
| --- | ---: | ---: |
| Career unknown + remembered unknown | 91 | 12 |
| Remembered selection rejected for low confidence | 7 | 6 |
| Classification-excluded / no-scoreable-requirements placeholder | 3 | 0 |
| Reported remembered conflict | 0 | 0 |
| Lexical suggestion attached, overlapping the rows above | 4 | 2 |

The classification denominator is separate: completed v3 Runs excluded **53 context + 64 not_requirement + 27 responsibility = 144 segments**; the local filter excluded 16 more. Excluded posting segments never become unknown Criteria. The failed v3 Run contributes classification diagnostics but no sealed report and is excluded from these report counts.

Raw v3 matching decisions were **13 selected memory IDs + 179 unknown**, with no conflict choices. Every selected ID had confidence below 0.70, so the former 0.85 selector gate rejected all of them. Some selected IDs were plainly unrelated, however: lowering the selector threshold alone would be incorrect. Raw career decisions were **3 meets + 19 partial + 50 unknown**. Every v3 career input generated three frozen chunks and all three were queried; the other audited materials generated three or five, also below the top-6 ceiling. Retrieval was not the dominant blocker in this sample; these counts do not certify that Jev interpreted every supplied passage correctly.

## Ten sampled unknown Criteria

All ten were retained by `requirement_filter`, had no applied qualification, zero accepted Evidence excerpts, and the rationale “Selected career materials do not provide enough evidence for this requirement.” All queried `c0`, `c1`, `c2`. `U` below means the actual `unknown` choice; values after `/` are confidence, not choice probability. Every memory row lists `rX_memory0` through `rX_memory7` in order.

| Evaluation / Run / Criterion | Requirement signal | Classification | Heading / filter | Category |
| --- | --- | --- | --- | --- |
| 112 / 150 / r45 | English communication and clear, concise technical explanations | must_have / 1.00 | headingless; included | remembered-low-confidence |
| 111 / 148 / r48 | Do not gloss over minor issues; small things done right | must_have / 0.92 | candidate requirements; included | remembered-low-confidence |
| 111 / 148 / r49 | Explain thoughts clearly, organized, concisely and accurately | must_have / 1.00 | candidate requirements; included | remembered-low-confidence |
| 111 / 148 / r50 | AI fluency, critical validation, reliability and user trust | must_have / 1.00 | candidate requirements; included | remembered-low-confidence |
| 110 / 146 / r37 | Ownership beyond isolated components, tickets or services | must_have / 0.96 | headingless; included | remembered-low-confidence |
| 110 / 146 / r39 | Pragmatic engineering instead of overengineering | must_have / 0.95 | headingless; included | remembered-low-confidence |
| 112 / 150 / r42 | 2+ years with React Native libraries | must_have / 1.00 | headingless; included | career-unknown / remembered-unknown |
| 112 / 150 / r43 | React Native cross-platform apps and native modules | must_have / 1.00 | headingless; included | career-unknown / remembered-unknown |
| 112 / 150 / r46 | Kubernetes experience | nice_to_have / 0.92 | Bonus Skills; included | career-unknown / remembered-unknown |
| 112 / 150 / r47 | E-commerce-industry experience | nice_to_have / 0.99 | Bonus Skills; included | career-unknown / remembered-unknown |

### Career decisions

```text
150:r45  r45_c0=U/0.78  r45_c1=U/0.74  r45_c2=meets/0.33
148:r48  r48_c0=U/0.55  r48_c1=U/0.37  r48_c2=U/0.75
148:r49  r49_c0=U/0.73  r49_c1=U/0.66  r49_c2=U/0.37
148:r50  r50_c0=U/0.68  r50_c1=U/0.56  r50_c2=U/0.42
146:r37  r37_c0=U/0.50  r37_c1=partially_meets/0.41  r37_c2=U/0.77
146:r39  r39_c0=U/0.73  r39_c1=U/0.71  r39_c2=U/0.91
150:r42  r42_c0=U/0.36  r42_c1=U/0.38  r42_c2=U/0.61
150:r43  r43_c0=U/0.69  r43_c1=U/0.73  r43_c2=U/0.78
150:r46  r46_c0=U/0.63  r46_c1=U/0.55  r46_c2=U/0.44
150:r47  r47_c0=U/0.68  r47_c1=partially_meets/0.18  r47_c2=U/0.20
```

### Saved-source discovery decisions

```text
Run:Criterion  memory0   memory1   memory2   memory3   memory4   memory5   memory6   memory7
150:r45        U/0.46    m35/0.66  U/0.96    U/0.50    m128/0.64 U/0.82    U/0.51    U/0.80
148:r48        U/0.74    U/0.58    U/0.93    U/0.60    U/0.85    m176/0.48 U/0.76    U/0.62
148:r49        m28/0.54  U/0.77    U/0.96    m125/0.48 U/0.64    U/0.92    U/0.91    U/0.93
148:r50        m28/0.44  U/0.84    U/0.95    m125/0.45 U/0.62    U/0.92    U/0.89    U/0.90
146:r37        U/0.42    m62/0.60  U/0.88    m114/0.55 U/0.69    m183/0.45 U/0.53    U/0.98
146:r39        U/0.86    m57/0.52  U/0.95    U/0.92    U/0.95    U/0.88    U/0.76    U/0.98
150:r42        U/0.98    U/0.99    U/0.97    U/0.99    U/0.98    U/0.97    U/0.99    U/0.97
150:r43        U/0.98    U/0.99    U/0.98    U/0.99    U/0.93    U/0.96    U/0.99    U/0.97
150:r46        U/0.90    U/0.85    U/0.93    U/0.96    U/0.96    U/0.96    U/0.94    U/0.97
150:r47        U/0.98    U/0.99    U/0.85    U/0.94    U/0.98    U/0.86    U/0.94    U/0.97
```

Reconstructed selected sources, all stored **Have**:

| Run / ID | Saved-statement signal |
| --- | --- |
| 150 / m35 | Comfortable working in cross-functional product teams with product managers/designers |
| 150 / m128 | Is an engineer not bound by labels |
| 148 / m176 | Strong understanding of designing, testing, validating and improving AI outputs |
| 148 / m28 | Italian problem-solving ability and predisposition for teamwork |
| 148 / m125 | Is an engineer not bound by labels |
| 146 / m62 | German statement of modern Angular knowledge |
| 146 / m114 | High intelligence, fast learning, bias to action and ownership mindset |
| 146 / m183 | Testing, localization tooling and CI pipelines |
| 146 / m57 | German clean-code/sustainable-architecture statement, rejecting mediocrity |

For example, neither Run 150 `m35` nor `m128` establishes English technical communication, even if its selector confidence were admitted. Run 148 selected problem-solving/teamwork and the engineer-label statement for ordinary communication. Independent applicability, not identity confidence, must decide whether a saved verdict can score.

### Per-group saved-verdict mixes

Each triple is **Have / Have not / Partially have**, reconstructed in offered ID order. Use Run 146's row for `r37/r39`, Run 148's row for `r48/r49/r50`, and Run 150's row for `r45/r42/r43/r46/r47`.

```text
Run  memory0  memory1  memory2  memory3  memory4  memory5  memory6  memory7
146  29/3/0   27/1/4   24/5/3   23/5/4   23/8/1   28/3/1   25/3/4   1/1/0
148  29/3/0   27/1/4   24/5/3   23/5/4   27/5/0   26/5/1   24/3/5   10/2/0
150  30/2/0   26/2/4   25/5/2   22/5/5   26/5/1   26/5/1   27/1/4   13/4/1
```

Related retained pre-Run Have statements included clear verbal/written communication, professional English proficiency, clear comprehensive technical documentation, communication with technical/nontechnical stakeholders, German ownership beyond ticket work, and German pragmatism/balanced maintainability and release cycles. The exact English compound, exact ordinary-communication phrasing for Run 148, and exact ownership/pragmatism phrasing for Run 146 were saved later and are excluded from those pre-Run replays. The four Run 150 controls also received their exact negative answers later. `r42` originally had only a lexical suggestion from “2 years of experience with React and TypeScript” / Have; React is not React Native, and that suggestion did not score.

## Red-capable feedback loop and supported changes

Commands from the repository root:

```powershell
cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- audit
cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- live
cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- minimal
cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- replay 110
cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- replay 111
cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- replay 112
```

After compiling, `src-tauri/target/debug/examples/recall.exe minimal communication` and `... minimal css` are second-scale minimized live loops. Both were run red twice: ordinary communication stayed unknown, and CSS3 knowledge earned only partial credit for pure CSS. Before the earlier v4 candidate, the 13-case live set was red on English compound, Italian translation, Python+AWS composition, incomplete compound coverage, and stored French B2 negative reuse; an offline report-seam regression was also red when weak selector confidence blocked confident applicability.

The supported shared changes are:

1. Full-profile grouped discovery followed by independent, binary source verification. Selector confidence never scores. Verification instructions **and criteria** bind literal source/requirement paths; negative/partial verification compares descriptions without exposing the stored verdict in its state.
2. Compare ordinary skill descriptions by meaning. Unquantified communication adjectives are not separate qualifications, and an employer's explanation of its CSS tooling is not an extra candidate skill. Actual skills, quantified levels/years, languages, domains, native fluency and certificates remain constraints.
3. Positive statements can support a complete component. Compose only independently verified Have components, retaining all original statements/verdicts. Full/negative/partial-scope verification and composition require 0.70; positive components require 0.50. Negative/partial verdicts require equivalent scope, and partial remembered credit cannot erase full CV Evidence.
4. Source sufficiency remains mandatory. A historical replay briefly became green through a programming/communication statement with no English evidence; the added provenance assertion caught it. Required language must occur in the actual source, never be inferred from English prose/programming languages. Composition quotes actual supporting statements and distinguishes complementary evidence from repeated language evidence; instructions/examples cannot supply missing facts.

The final live set checks **15 cases** with a 112-statement mixed profile: atomic skill, paraphrase, English compound, translation, cross-group composition, positive superset transfer, incomplete coverage, stored partial, stored negative, native/certificate guards, genuine contradiction, CV-only scoring, ordinary communication and pure CSS. The **12-case minimal set** adds duplicate-language and general-communication controls, English+technical-documentation composition, strict years/domain controls, contradiction detection and a separate career-only case. Assertions check provenance as well as status; both final loops pass. English-only or general-communication statements remain partial for a technical compound, rather than manufacturing technical ability.

## Accepted historical replays with pre-Run qualifications

These outputs are read-only reconstructions using the original frozen posting/snapshots. No later exact Confirmation is offered.

| Evaluation / original Run | Saved entries | Original sealed report | Latest accepted v4 output | Remembered Criteria | Runtime |
| --- | ---: | --- | --- | ---: | ---: |
| 110 / 146 | 226 | 5 partial, 6 unknown | 6 meets, 5 partial, 0 unknown | 11 | 31.690 s |
| 111 / 148 | 236 | 7 unknown | 5 meets, 2 partial, 0 unknown | 7 | 31.951 s |
| 112 / 150 | 242 | 1 partial, 5 unknown | 1 meets, 1 partial, 4 unknown | 2 | 11.207 s |

Thus unknowns fell **18 → 4** over 24 Criteria; 20 final Criteria use remembered support. Status improvements are not themselves proof of perfect semantic precision: the loops also check negative/scope controls and supporting sources. The repeated Run 150 English replay passed with actual language and technical sources; its composition confidence was **0.70 and 0.73** in the two accepted final checks. The minimized English+technical-documentation case passed at 0.70–0.73. These are close to the 0.70 gate, so provider variation can still leave a result partial; this is not a guarantee of identical output on every future call. One final `replay 111` received malformed provider output and failed closed with no history write; its subsequent invocation produced the accepted output above.

Remaining unknowns are the four Run 150 controls: React Native libraries with 2+ years, native-module mobile integration, Kubernetes, and e-commerce-industry experience. The retained pre-Run profile does not establish their requested specifics; later exact answers must not be used to claim historical recall. The three-year React/HTML/CSS criterion stays partial because shorter/generic React evidence cannot establish the quantified years. AI judgment/reliability requirements can remain partial when their full conditions are not confidently established. Applying all saved statements does not mean promoting every related statement to full credit.

## Verification receipts

- Full Rust suite: **88 passed, 0 failed, 4 ignored** including the separate native credential-store test; optional administrator-database tests do not run without their explicit environment. The new HTTP regression covers transport validation → weak-confidence discovery → independent components → composition → accepted report with original source provenance.
- Frontend: **78 tests passed**, including original Have-source display for full/partial compounds and links into Settings; prototype self-check passed.
- TypeScript typecheck and whitespace diff check passed.
- Desktop build passed: `npm run tauri -- build --debug --no-bundle -- -j 2`, including the production frontend build and typecheck. The embedded v4 executable is `src-tauri/target/debug/jobfinder.exe`.
- Persisted historical acceptance passed: `cargo run --manifest-path "src-tauri/Cargo.toml" --example recall -j 2 -- retry 112` used all 248 current qualifications, created **Evaluation 113 / Run 152**, and reloaded the accepted v4 report with **1 meets, 4 misses, 1 partial, 0 unknown**, all six using remembered support. Assertions verified identical posting, snapshot count, frozen content/source identities, report ownership, and preservation of Evaluation 112's Run count and sealed Run 150 report. This full-current-profile receipt includes later exact corrections and proves persistence/acceptance, not the semantic recall improvement measured by the pre-Run replays.
