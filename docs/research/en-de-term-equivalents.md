# English↔German term equivalents for matching: which open source?

Research for issue #82 (part of map #73). Date: 2026-11-21.

## Question

Which openly licensed source can supply English↔German equivalents for the
matcher's terms (skills, tasks, and job vocabulary such as
Entwicklung↔development and Kenntnisse↔experience), so an English Primary CV
can be matched lexically against German requirements and the other way round?
For each candidate: licence (it must be safe to ship inside a private,
possibly commercial desktop app), coverage of software and tech vocabulary,
size, file format, how it could ship offline in the Rust binary, and how it
compares with hand-curating a small table like
`src-tauri/src/documents/technologies.rs`.

## Short answer

- **Ship a hand-curated bilingual concept table.** Write it in code next to
  `canonical()` in `src-tauri/src/documents.rs`. It should hold a few hundred
  job-vocabulary concepts, and each concept should list its English and German
  surface forms, including German inflections and common compounds.
- **Use ESCO as the reference** when choosing and wording entries. It is the
  only candidate that is commercially reusable without share-alike or copyleft
  terms, covers job and skill vocabulary in both languages, and comes from an
  owner whose reuse terms are clear.
- **Do not bundle a general bilingual dictionary.** The open ones (Wiktionary
  via WikDict or kaikki, Ding or FreeDict, ConceptNet) are all share-alike or
  GPL. Their raw translations are also too ambiguous to use as automatic match
  expansions (see the measurements below).
- **dict.cc and MUSE are not options.** dict.cc forbids redistribution, and
  MUSE is licensed for non-commercial use only.

## How the matcher works today (why the source shape matters)

- `meaningful_tokens` lowercases the text, splits it into single word tokens
  (keeping `+ # . / -`) and drops `STOPWORDS`. `expand_token` splits a token on
  `. / -` and then passes each piece through `canonical()`.
  `canonical()` is a hard-coded `match` that maps English synonyms to one
  canonical key, for example `"tests" | "testing" | ... => "test"`,
  `"integration" | ... => "integrate"`, `"k8s" => "kubernetes"`
  (`src-tauri/src/documents.rs`, `fn expand_token`, `fn canonical`).
- There is no stemmer and no decompounder. German *Softwareentwicklung* is a
  single token, so it never meets the English tokens `software` and
  `development` unless a table says so.
- `technologies.rs` is a separate curated list of 69 named technologies, each
  with a display name and aliases. It is language-neutral by nature (*Python*
  is *Python* in a German posting) and deliberately excludes generic words
  ("APIs", "Datenbanken", "KI"). It needs no translation work.

So what the matcher needs is a **token → concept key** mapping, where the
English and German surface forms of a concept share one key. This is the same
shape as `canonical()`, extended to two languages. A source is useful only to
the extent that it can produce that mapping without bringing in false matches.

## Candidates

### 1. ESCO (European Skills, Competences, Qualifications and Occupations)

- **Licence.** The ESCO FAQ says that under Commission Decision 2011/833/EU
  the classification "can be downloaded, used, reproduced and reused for any
  purpose", free of charge. Use must be acknowledged with a published statement
  (for services: "This service uses the ESCO classification ..."), and any
  modified or adapted version must be marked as such
  ([ESCO FAQ](https://esco.ec.europa.eu/en/about-esco/faq)). The EU's copyright
  notice says reuse of EU-owned editorial content is authorised under
  CC BY 4.0, implemented through Decision 2011/833/EU
  ([data.europa.eu copyright notice](https://data.europa.eu/en/copyright-notice)).
  There is no share-alike and no copyleft. Commercial use is allowed with
  attribution plus a note that the data was modified.
- **Size and versions.** The current version is v1.2.1 (last updated
  10/12/2025), in 28 languages
  ([download page](https://esco.ec.europa.eu/en/use-esco/download)). v1.2
  has about 3,039 occupations and 13,939 skill/competence/knowledge concepts
  ([v1.2 launch deck](https://esco.ec.europa.eu/system/files/2024-05/V1.2%20Launch%20-%20ESCO%20SEC%20combined%20-%20final%20clean.pdf)).
- **Format.** RDF, TTL, ODS, CSV, XML and JSON-LD. CSV and ODS come one
  language per file; RDF and TTL come as one all-language file. The download
  needs an email address (the link is mailed). There is also a downloadable
  "Local API" zip ([download page](https://esco.ec.europa.eu/en/use-esco/download),
  [FAQ](https://esco.ec.europa.eu/en/about-esco/faq)).
- **Shape.** Concepts with a preferred label and alternative labels in each
  language, linked by URI, so EN↔DE is exact at the concept level. The labels
  are phrases, not single words.
- **Tech coverage (measured with the public ESCO API, `ec.europa.eu/esco/api/search`, 2026-11-21):**

  | Query (EN) | ESCO hit (EN | DE) |
  |---|---|
  | python | Python (computer programming) | Python (Computerprogrammierung) |
  | TypeScript, SQL, JavaScript, PostgreSQL, DevOps | present, German label identical |
  | Ruby, Swift | present as "X (computer programming)" |
  | agile project management | Agile project management | agiles Projektmanagement |
  | machine learning | utilise machine learning | maschinelles Lernen einsetzen |
  | work in teams | work in teams | in Teams arbeiten |
  | communication | communication | Kommunikation |
  | teamwork principles | teamwork principles | Prinzipien der Teamarbeit |
  | software developer (occupation) | software developer | Softwareentwickler/Softwareentwicklerin; EN alt labels include "software engineer", "programmer", "application developer"; DE alt labels "Softwareentwickler", "Softwareentwicklerin", "Software-Developer" |
  | Kubernetes, Docker, Kotlin, React, Rust (language), Angular | **no matching concept** |
  | Git | only "tools for software configuration management" |
  | unit testing | perform software unit testing | Softwarekomponenten-Tests durchführen |

  Takeaways: ESCO is good for occupation titles and for soft-skill and
  method vocabulary, which is exactly the bilingual gap. It trails current
  tooling, but those names are language-neutral and already covered by
  `technologies.rs`. It does not contain job-ad function words such as
  *Kenntnisse*, *Erfahrung*, *Aufgaben* or *Anforderungen*.
- **Offline shipping.** You could extract the EN and DE preferred and
  alternative labels for a chosen subset (the ICT skills, transversal skills
  and a few occupation groups) into a TSV, check it in, and embed it with
  `include_str!`, or generate a Rust `const` table. Because the download is
  gated by email, the extract has to be a checked-in artifact, not a build-time
  fetch. The whole multi-language corpus is unnecessary. I did not measure the
  size of a label-only EN+DE extract.
- **Fit for lexical matching.** Weak if used raw. Labels like "Softwareentwicklungsmethoden" ↔
  "software design methodologies" give phrase-level equivalence, not
  token-level. To feed `canonical()` you would still pick and split terms by
  hand. Its main value is as an authoritative, attribution-only reference for
  the curated table.

### 2. Wiktionary-derived dictionaries (WikDict, kaikki.org / Wiktextract, DBnary)

- **Licence.** Wiktionary text is CC BY-SA 4.0 (and GFDL for contributor
  text). Reusers who modify or add to it must license their changes under
  CC BY-SA 4.0 or later, credit the authors and mark the changes
  ([Wikimedia Terms of Use §7](https://foundation.wikimedia.org/wiki/Policy:Terms_of_Use),
  [Wiktionary:Copyrights](https://en.wiktionary.org/wiki/Wiktionary:Copyrights)).
  WikDict says its data is "extracted from Wiktionary by the DBnary project"
  and is licensed CC BY-SA. Its code is MIT
  ([WikDict about](https://www.wikdict.com/page/about)). The Wiktextract code
  is MIT, and its README states no separate data licence, so the data keeps
  Wiktionary's licence
  ([wiktextract](https://github.com/tatuylonen/wiktextract)).
- **Share-alike consequence.** A filtered or re-shaped extract is very likely
  Adapted Material, so that table file would have to be published under
  CC BY-SA with attribution. CC's FAQ says a collection may carry its own
  licence, but "this does not change the license applicable to the original
  material", and under 4.0 sui generis database rights are licensed alongside
  copyright ([CC FAQ](https://creativecommons.org/faq/)). In practice the
  app's own code probably stays private, but the embedded table becomes a
  BY-SA file that anyone receiving the app may reuse. This adds compliance
  work (notices, a clear separation of the data file) and leaves some legal
  uncertainty for a closed commercial binary. This is not legal advice.
- **Size and format.**
  - WikDict SQLite: `de-en.sqlite3` is 26.5 MB and `en-de.sqlite3` is 20.9 MB
    (measured 2026-11-21). `de-en` has 143,736 `simple_translation` rows and
    165,298 sense-level `translation` rows with a `score` and an `importance`
    column ([downloads](https://download.wikdict.com/dictionaries/)).
    Stardict and TEI builds are also available.
  - kaikki.org JSONL: the English-edition extract is 24.8 GB raw (2.9 GB gz),
    and the German edition is 2.9 GB raw (296 MB gz), with a `translations`
    field per sense
    ([kaikki raw data](https://kaikki.org/dictionary/rawdata.html)).
- **Coverage (measured on a 66-term job-vocabulary probe, see below).** Good
  for general job vocabulary (Erfahrung→experience, Anforderung→requirement,
  Wartung→maintenance, Schnittstelle→interface, Qualitätssicherung→quality
  assurance, Praktikum→internship, skalierbar). It misses some job-ad words
  (Teamfähigkeit, Werkstudent→"alternate", Projektleitung, frontend, backend,
  skills).

### 3. Ding de-en.txt / FreeDict eng-deu, deu-eng

- **Licence.** Ding's `de-en.txt` Readme: "Copyright (c) Frank Richter
  1995-2020, GNU public license, see COPYING", and COPYING is GPL version 2
  ([Ding de-en directory](https://ftp.tu-chemnitz.de/pub/Local/urz/ding/de-en/),
  [Ding home](https://www-user.tu-chemnitz.de/~fri/ding/)). FreeDict's
  eng-deu 1.9-fd1 (460,315 headwords) and deu-eng 1.9-fd1 (517,534 headwords)
  ([FreeDict downloads](https://freedict.org/downloads/)) are converted from
  Ding by FreeDict's `ding2tei` importer, which exists "to convert the Ding
  deu-eng dictionary into the TEI format, to be used within the FreeDict
  project" ([freedict/tools ding2tei](https://github.com/freedict/tools/tree/master/importers/ding2tei)),
  so they inherit the GPL.
- **Consequence.** Compiling GPL data into the Rust binary (`include_str!`)
  risks making the distributed binary a GPL-covered combined work. That is
  incompatible with a closed commercial app. Shipping it as a separate,
  user-replaceable file would reduce but not remove this risk.
- **Size and format.** `de-en.txt.xz` is 5.6 MB, plain text, one line per
  entry in the form `German | ... :: English | ...` (205,389 entry lines,
  measured). FreeDict also ships TEI, dictd and StarDict.
- **Coverage.** The broadest of the candidates, with domain tags such as
  `[comp.]`, but the most polysemous (see below).

### 4. dict.cc

The terms for the downloadable translation file allow personal use only "as
long as the data is not passed on or published". Programs that use the data
must be GPL, the data "may not be shipped with the program", and any other use
needs written permission
([dict.cc file request terms](https://www1.dict.cc/translation_file_request.php)).
**Excluded.**

### 5. Open Multilingual Wordnet / OdeNet (German), OpenThesaurus

- **OdeNet** (Open German WordNet): CC BY-SA 4.0, code MIT. It was built by
  combining the OpenThesaurus German synonym lexicon with Princeton WordNet's
  English data, and it links to the Interlingual Index, so it can provide
  EN↔DE through shared synsets
  ([OdeNet README](https://github.com/hdaSprachtechnologie/odenet)). It is a
  single `odenet_oneline.xml` (24.4 MB). The latest release is v1.4
  (2021-09-16), so it is stale. The English side is general WordNet vocabulary
  with little software terminology. It has the same share-alike burden as
  Wiktionary.
- **OpenThesaurus**: CC BY-SA 4.0 or LGPL, at the user's choice. It is a plain
  text zip of 1.59 MB or a MySQL dump of 6.41 MB
  ([OpenThesaurus download](https://www.openthesaurus.de/about/download)). It
  is **German↔German only**. That can help normalise German synonyms
  (e.g. *Kenntnisse/Know-how*), but it does not cross languages.

### 6. Others considered

- **Wikidata**: all structured data, including Lexemes, is CC0
  ([Wikidata:Licensing](https://www.wikidata.org/wiki/Wikidata:Licensing)).
  Its item labels in en and de cover named technologies well, but those names
  are already language-neutral. I did not measure how well the Lexeme sense
  translations cover job vocabulary. CC0 makes it the cleanest licence if a
  future need appears.
- **ConceptNet 5**: CC BY-SA 4.0, partly built from Wiktionary. Its wiki was
  last edited in 2019 and it shows no sign of maintenance
  ([ConceptNet licence page](https://github.com/commonsense/conceptnet5/wiki/Copying-and-sharing-ConceptNet)).
  It brings no advantage over WikDict.
- **MUSE bilingual dictionaries** (Facebook Research, includes en-de and
  de-en): the repository LICENSE is **CC BY-NC 4.0**
  ([MUSE](https://github.com/facebookresearch/MUSE)). **Excluded** for
  commercial use.
- **IATE** (EU terminology): TBX or CSV export, only for logged-in users, with
  separate conditions of use
  ([IATE download help](https://online-help.iate.europa.eu/technical-info/iate-download/)).
  It covers EU legal and administrative terminology, not job-ad vocabulary.
  Not pursued.

## Measurement: does a general dictionary give safe match expansions?

Probe: a throwaway script looked up 38 German and 28 English job-ad words by
exact headword in WikDict `de-en`/`en-de` `simple_translation` and by
first-alternative match in Ding `de-en.txt` (both downloaded 2026-11-21). Selected results (WikDict first, Ding second):

| Term | WikDict | Ding (first lines) | Problem for matching |
|---|---|---|---|
| Entwicklung | development | development; progression | fine |
| Kenntnisse | literacy | knowledge; proficiency | the job-ad sense ≈ "experience with" is in **neither** |
| Erfahrung | experience | experience | fine |
| Aufgabe | task, job, **abandonment**, duty | job, stint | false senses |
| Kunde | customer, client, **news**, area | taker, customer | false senses |
| Sicherheit | safety, security, certainty, confidence | certitude, sureness | IT "security" vs "safety" vs "certainty" |
| Umsetzung | **repotting**, transplantation, implementation | promotion, effectuation | the right sense is buried |
| deployment (EN→DE) | Anordnung, **Aufmarsch**, Aufstellung, Auslieferung | Aufstellung (von Truppen) | the military sense comes first |
| framework (EN→DE) | Gerüst, Fachwerk, Programmiergerüst | Baugerippe, Gerüst | the software sense is rare |
| Werkstudent | alternate | (none) | wrong or missing |
| Teamfähigkeit, frontend, backend, skills | (none) | (none) | missing |

Conclusion: expanding tokens automatically through any general dictionary would
inflate overlap with wrong senses (*Aufmarsch*, *repotting*, *news*). The
matcher feeds IDF-weighted overlap, so these false expansions would turn
straight into false evidence. The domain sense also differs from the
dictionary sense where it matters most (*Kenntnisse in X* ≈ "experience
with X"). Only a human-chosen mapping gets these right.

## Comparison with hand-curating a table

| | Curated table in code | ESCO extract | Wiktionary (WikDict) | Ding/FreeDict |
|---|---|---|---|---|
| Licence for closed commercial app | own work | reuse for any purpose; attribution + "modified" note | CC BY-SA (share-alike on the table) | GPL-2.0 (copyleft) |
| Shape fits `canonical()` | yes (designed for it) | phrases; needs splitting | word→word, polysemous | word→word, very polysemous |
| Job-ad function words (Kenntnisse, Aufgaben) | yes | no | partial, wrong sense | partial, wrong sense |
| Soft skills / methods | yes | **strong** | partial | partial |
| Named technologies | already in `technologies.rs` | partial, lags | partial | partial |
| German inflections / compounds | listed explicitly | some alt labels | lemmas only | lemmas, some compounds |
| Size in binary | a few KB | estimate: low MB for a subset (unmeasured) | 20–26 MB per direction | ~5.6 MB xz |
| Testable, deterministic | yes (unit tests like `technologies.rs`) | yes | yes | yes |
| Maintenance | manual, small | re-extract per ESCO release | re-extract | re-extract |

## Recommendation

1. **Hand-curate a bilingual concept table** in a new
   `src-tauri/src/documents/equivalents.rs` (or by extending `canonical()`).
   Each entry is one concept key with English and German surface forms, e.g.
   `develop ← development, develop, developing, Entwicklung, entwickeln, Weiterentwicklung, Softwareentwicklung`,
   and `experience ← experience, Erfahrung, Erfahrungen, Berufserfahrung, Kenntnisse, Kenntnissen`.
   List German plurals, case forms and common compounds explicitly, because the
   matcher has no stemmer or decompounder. Follow the `technologies.rs`
   discipline of excluding over-generic words and adding a regression test for
   every entry.
2. **Seed and check the table against ESCO.** Use ESCO's EN/DE preferred and
   alternative labels for skills, methods and occupation titles. Add the ESCO
   acknowledgement statement to the app's About/notices if any ESCO wording is
   copied in, and mark it as modified. Plain dictionary facts ("Wartung =
   maintenance") looked up while writing entries by hand are not a reason to
   ship any dictionary.
3. **Do not ship WikDict, Ding/FreeDict, ConceptNet or OdeNet.** If a larger
   automatic layer is ever wanted, the only clean licence is ESCO
   (attribution-only) or Wikidata (CC0). Re-check this decision before
   embedding anything share-alike.
4. **Size target.** About 150–300 concepts drawn from the example postings in
   the v4 example set (map #73) should cover the vocabulary that actually
   appears. The CLAR AI case and the German fixture CV are the first test
   inputs.

## Open points for the matching ticket

- Should the table also handle compound splitting generally (*Softwareentwicklung*
  → *software* + *entwicklung*), or only list known compounds? Listing is
  deterministic and testable. A general splitter is not part of this research.
- Function-word equivalences such as *Kenntnisse in*↔*experience with* are
  pragmatic, not lexical, so they need an explicit product decision about how
  much weight they carry.
