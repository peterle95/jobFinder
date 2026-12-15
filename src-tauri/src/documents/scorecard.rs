//! Example Set checks at the compose seam. Labels never come from the generator.
use super::{
    compose,
    letter::{Slot, Template},
    resolve, technologies, text_language, CvSource, DocumentLanguage, Output, Request,
    LETTER_TEST_DATE,
};
use crate::setup;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

const EXPECTED: &str = include_str!("../fixtures/examples/scorecard-expected.txt");
const SOURCES: [&str; 2] = ["direct", "saved"];
const VARIANTS: [&str; 2] = ["bare", "full"];
const BULLET_ORDER: &str = "bullet-order";
const CV_COMPLETENESS: &str = "cv-completeness";
const CV_INTEGRITY: &str = "cv-integrity";
// Report this part of CV integrity separately so the v3 provenance gap
// doesn't hide a regression in the rendered CV or its recorded quotes.
const CV_SLOT_REUSE: &str = "cv-slot-reuse";
const EXTRACTION: &str = "extraction";
const LANGUAGE: &str = "language";
const LETTER_FORM: &str = "letter-form";
const LETTER_LENGTH: &str = "letter-length";
const SKILLS_ORDER: &str = "skills-order";
const LETTER_SOURCES: &str = "sources";
const TOP_REQUIREMENTS: &str = "top-requirements";
const CHECKS: &[&str] = &[
    BULLET_ORDER,
    CV_COMPLETENESS,
    CV_INTEGRITY,
    CV_SLOT_REUSE,
    EXTRACTION,
    LANGUAGE,
    LETTER_FORM,
    LETTER_LENGTH,
    SKILLS_ORDER,
    LETTER_SOURCES,
    TOP_REQUIREMENTS,
];
const FULL_CHECK: &str = "prepared-paragraph";

struct Pair {
    id: &'static str,
    lang: &'static str,
    cv: &'static str,
    cv_labels: &'static str,
    posting: &'static str,
    posting_labels: &'static str,
    evaluation: &'static str,
    labels: &'static str,
    prepared: &'static str,
    additional_frozen_cvs: &'static [(&'static str, &'static [u8])],
}

macro_rules! examples {
    ($($test:ident: $id:literal, $posting:literal, $lang:literal $(, $other:literal)?;)*) => {
        const PAIRS: &[&str] = &[$($id),*];
        $(
        #[test]
        fn $test() {
            run(Pair {
                id: $id,
                lang: $lang,
                cv: include_str!(concat!("../fixtures/examples/cv-", $lang, ".md")),
                cv_labels: include_str!(concat!("../fixtures/examples/cv-", $lang, ".labels.json")),
                posting: include_str!(concat!("../fixtures/examples/", $posting, "/posting.txt")),
                posting_labels: include_str!(concat!(
                    "../fixtures/examples/", $posting, "/posting.labels.json"
                )),
                evaluation: include_str!(concat!(
                    "../fixtures/examples/", $posting, "/evaluation.json"
                )),
                labels: include_str!(concat!(
                    "../fixtures/examples/", $posting, "/", $lang, ".labels.json"
                )),
                prepared: include_str!(concat!("../fixtures/examples/prepared-", $lang, ".md")),
                additional_frozen_cvs: &[$((
                    concat!("cv-", $other, ".md"),
                    include_bytes!(concat!("../fixtures/examples/cv-", $other, ".md")),
                ))?],
            });
        }
        )*
    };
}

examples! {
    scorecard_clar_ai: "clar-ai", "clar-ai", "en";
    scorecard_clean_de: "clean-de", "clean-de", "de";
    scorecard_clean_en: "clean-en", "clean-en", "en";
    scorecard_innosolv_de: "innosolv-de", "innosolv", "de", "en";
    scorecard_innosolv_en: "innosolv-en", "innosolv", "en", "de";
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostingLabels {
    company: String,
    role: String,
    company_descriptions: BTreeMap<String, String>,
    excluded_posting_lines: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CvLabels {
    applicant_name: String,
    skills: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairLabels {
    top_requirements: Vec<TopRequirement>,
    relevant_bullets_by_job: BTreeMap<String, Vec<String>>,
    relevant_skills: BTreeMap<String, Vec<String>>,
    fitting_prepared_paragraphs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopRequirement {
    posting_line: String,
    accepted_cv_lines: Vec<String>,
}

fn fixture<T: DeserializeOwned>(text: &str, name: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|err| panic!("{name}: {err}"))
}

fn run(pair: Pair) {
    let posting: PostingLabels = fixture(pair.posting_labels, pair.id);
    let cv: CvLabels = fixture(pair.cv_labels, pair.id);
    let labels: PairLabels = fixture(pair.labels, pair.id);
    let evaluation: Value = fixture(pair.evaluation, pair.id);
    let prepared = validate_fixtures(&pair, &posting, &cv, &labels);
    let language = if pair.lang == "de" {
        DocumentLanguage::German
    } else {
        DocumentLanguage::English
    };
    let kinds = ["cv".into(), "cover_letter".into()];
    let files = tempfile::tempdir().unwrap();
    let path = format!("cv-{}.md", pair.lang);
    // InnoSolv has both languages frozen. Put the other CV first so explicit
    // selection, rather than snapshot order, must choose the wording source.
    let inputs: Vec<_> = pair
        .additional_frozen_cvs
        .iter()
        .copied()
        .chain([(path.as_str(), pair.cv.as_bytes())])
        .map(|(name, bytes)| {
            let file = files.path().join(name);
            fs::write(&file, bytes).unwrap();
            (setup::display_path(&file.canonicalize().unwrap()), bytes)
        })
        .collect();
    let snapshots: Vec<_> = inputs
        .iter()
        .map(|(path, bytes)| (path.as_str(), *bytes))
        .collect();
    let configured = |name: &str| {
        inputs
            .iter()
            .find(|(path, _)| Path::new(path).file_name().is_some_and(|file| file == name))
            .map(|(path, _)| path)
    };
    let config = fixture::<setup::Config>(
        &serde_json::json!({
            "repository": setup::display_path(&files.path().canonicalize().unwrap()),
            "workingDirectory": "",
            "englishPrimaryCvPath": configured("cv-en.md"),
            "germanPrimaryCvPath": configured("cv-de.md"),
            "primaryCvsConfigured": true,
            "dbHost": "", "dbPort": 0, "dbName": "", "dbUser": ""
        })
        .to_string(),
        pair.id,
    );
    let mut failures = BTreeMap::<String, Vec<String>>::new();
    let mut harness_errors = Vec::new();
    for source in SOURCES {
        let saved = source == "saved";
        let cv_source = if saved {
            CvSource::Frozen(&snapshots)
        } else {
            CvSource::Current
        };
        let selected = resolve(&config, pair.posting, Some(language), cv_source).primary_cv;
        for variant in VARIANTS {
            let run = format!("{} / {source} / {variant}", pair.id);
            let mut fail = |check: &str, detail: String| {
                failures
                    .entry(format!("{run} / {check}"))
                    .or_default()
                    .push(detail);
            };
            let full = variant == "full";
            let prepared = if full { prepared.as_slice() } else { &[] };
            let request = Request {
                posting: pair.posting,
                report: saved.then_some(&evaluation),
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: Some(&posting.company),
                role: Some(&posting.role),
                focus: full.then(|| posting.company_descriptions[pair.lang].as_str()),
                source: full.then_some("user"),
                source_url: None,
            };
            let output = selected
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|primary_cv| {
                    compose(
                        &request,
                        language,
                        primary_cv,
                        crate::sources::PreparedInput::from_snapshot(
                            full.then_some(pair.prepared.as_bytes()),
                        ),
                    )
                });
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/scorecard")
                .join(format!("{}-{source}-{variant}", pair.id));
            let artifacts = match output {
                Ok(output) => match documents(&output) {
                    Some((cv_text, letter)) => {
                        score_cv(pair.cv, cv_text, pair.lang, &cv, &labels, &mut fail);
                        if let Some(letter) = letter {
                            for line in letter.lines() {
                                if line != line.trim_end() {
                                    harness_errors.push(format!(
                                        "{run}: rendered letter line ends with whitespace: {line:?}"
                                    ));
                                }
                            }
                            score_letter(
                                letter, &pair, &posting, &cv, &labels, prepared, full, &output,
                                &mut fail,
                            );
                        }
                        for requirement in &output.coverage.requirements {
                            for excluded in &posting.excluded_posting_lines {
                                if overlaps(&requirement.title, excluded) {
                                    fail(
                                        EXTRACTION,
                                        format!(
                                            "{:?} leaks into {:?}",
                                            excluded, requirement.title
                                        ),
                                    );
                                }
                            }
                        }
                        write_artifacts(&dir, Some((cv_text, letter)), None)
                    }
                    None => {
                        let detail =
                            "composition did not return the requested document kinds exactly once";
                        harness_errors.push(format!("{run}: {detail}"));
                        write_artifacts(&dir, None, Some(detail))
                    }
                },
                Err(err) => {
                    let detail = format!("{}: {}", err.code, err.message);
                    harness_errors.push(format!("{run}: {detail}"));
                    write_artifacts(&dir, None, Some(&detail))
                }
            };
            if let Err(err) = artifacts {
                harness_errors.push(format!("{run}: writing {}: {err}", dir.display()));
            }
        }
    }
    let expected = expectations(pair.id);
    let actual: BTreeSet<_> = failures.keys().map(String::as_str).collect();
    for (key, details) in &failures {
        for detail in details {
            eprintln!("{key}: {detail}");
        }
    }
    let new: Vec<_> = actual.difference(&expected).copied().collect();
    let passing: Vec<_> = expected.difference(&actual).copied().collect();
    assert!(
        new.is_empty() && passing.is_empty() && harness_errors.is_empty(),
        "new:\n{}\nnow passing:\n{}\nharness errors:\n{}",
        new.join("\n"),
        passing.join("\n"),
        harness_errors.join("\n")
    );
}

fn expectations(pair: &str) -> BTreeSet<&'static str> {
    let mut all = BTreeSet::new();
    for line in EXPECTED
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let fields: Vec<_> = line.split(" / ").collect();
        assert!(
            matches!(fields.as_slice(), [id, source, variant, check]
                if PAIRS.contains(id) && SOURCES.contains(source) && VARIANTS.contains(variant)
                     && (CHECKS.contains(check) || (*variant == "full" && *check == FULL_CHECK))),
            "invalid Scorecard expectation: {line}"
        );
        assert!(all.insert(line), "duplicate Scorecard expectation: {line}");
    }
    all.into_iter()
        .filter(|line| line.split_once(" / ").unwrap().0 == pair)
        .collect()
}

fn documents(output: &Output) -> Option<(&str, Option<&str>)> {
    match output.documents.as_slice() {
        [cv, letter] if cv.kind == "cv" && letter.kind == "cover_letter" => {
            Some((&cv.content, Some(&letter.content)))
        }
        _ => None,
    }
}

fn write_artifacts(
    dir: &Path,
    docs: Option<(&str, Option<&str>)>,
    error: Option<&str>,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let (cv, letter) = docs.map_or((None, None), |(cv, letter)| (Some(cv), letter));
    for (name, content) in [
        ("cv.md", cv),
        ("cover-letter.md", letter),
        ("composition-error.txt", error),
    ] {
        let path = dir.join(name);
        if let Some(content) = content {
            fs::write(path, content)?;
        } else if let Err(err) = fs::remove_file(path) {
            if err.kind() != io::ErrorKind::NotFound {
                return Err(err);
            }
        }
    }
    Ok(())
}

fn validate_fixtures<'a>(
    pair: &Pair,
    posting: &PostingLabels,
    cv: &CvLabels,
    labels: &'a PairLabels,
) -> Vec<(&'a str, &'static str)> {
    let mut errors = Vec::new();
    let posting_lines: BTreeSet<_> = pair.posting.lines().map(str::trim).collect();
    let cv_lines: BTreeSet<_> = pair.cv.lines().map(unmarked).collect();
    for line in &posting.excluded_posting_lines {
        if !posting_lines.contains(line.as_str()) {
            errors.push(format!("excluded posting line not found: {line:?}"));
        }
    }
    if !(3..=5).contains(&labels.top_requirements.len()) {
        errors.push("expected 3–5 labelled top requirements".to_owned());
    }
    let mut top = BTreeSet::new();
    for req in &labels.top_requirements {
        let line = req.posting_line.as_str();
        if !posting_lines.contains(line)
            || posting.excluded_posting_lines.contains(&req.posting_line)
            || !top.insert(line)
        {
            errors.push(format!(
                "unknown, excluded or duplicate top requirement: {line:?}"
            ));
        }
        for evidence in &req.accepted_cv_lines {
            if !cv_lines.contains(evidence.as_str()) {
                errors.push(format!(
                    "accepted evidence not found for {line:?}: {evidence:?}"
                ));
            }
        }
    }
    if !pair
        .cv
        .lines()
        .any(|line| line.strip_prefix("# ") == Some(&cv.applicant_name))
    {
        errors.push(format!(
            "applicant name not found as CV title: {:?}",
            cv.applicant_name
        ));
    }
    for (job, relevant) in &labels.relevant_bullets_by_job {
        if let Some(bullets) = job_bullets(pair.cv, job) {
            for bullet in relevant {
                if !bullets.contains(&bullet.as_str()) {
                    errors.push(format!("bullet not found under {job:?}: {bullet:?}"));
                }
            }
        } else {
            errors.push(format!("job not found: {job:?}"));
        }
    }
    let rendered: BTreeMap<_, _> = skills(pair.cv, pair.lang)
        .into_iter()
        .map(|(group, items)| {
            (
                group.to_owned(),
                items.into_iter().map(str::to_owned).collect(),
            )
        })
        .collect();
    if rendered != cv.skills {
        errors.push(format!(
            "CV Skills labels differ from the fixture: labelled {:?}; actual {rendered:?}",
            cv.skills
        ));
    }
    for (group, items) in &labels.relevant_skills {
        for item in items {
            if !cv
                .skills
                .get(group)
                .is_some_and(|known| known.contains(item))
            {
                errors.push(format!(
                    "relevant skill not found under {group:?}: {item:?}"
                ));
            }
        }
    }
    if !posting
        .company_descriptions
        .get(pair.lang)
        .is_some_and(|s| !s.trim().is_empty())
    {
        errors.push(format!(
            "missing confirmed Company Description for {}",
            pair.lang
        ));
    }
    let mut prepared = Vec::new();
    for id in &labels.fitting_prepared_paragraphs {
        let text = pair
            .prepared
            .split("\n## ")
            .map(|entry| entry.strip_prefix("## ").unwrap_or(entry))
            .filter_map(|entry| {
                let mut lines = entry.lines();
                let title = lines.next()?;
                let metadata = lines.next()?;
                let body = lines.find(|line| !line.trim().is_empty())?;
                (title == id
                    && metadata.split(" | ").next() == Some(&format!("lang: {}", pair.lang))
                    && lines.all(|line| line.trim().is_empty()))
                .then_some(body)
            })
            .collect::<Vec<_>>();
        match text.as_slice() {
            [body] => prepared.push((id.as_str(), *body)),
            _ => errors.push(format!(
                "fitting Prepared Paragraph missing, malformed or duplicated: {id:?}"
            )),
        }
    }
    assert!(
        errors.is_empty(),
        "{} fixture drift:\n{}",
        pair.id,
        errors.join("\n")
    );
    prepared
}

// Only the Example Set's Markdown shapes are needed here, not the generator's parser.
fn heading(line: &str) -> Option<(usize, &str)> {
    let (marker, text) = line.trim().split_once(' ')?;
    (!marker.is_empty() && marker.bytes().all(|b| b == b'#')).then_some((marker.len(), text.trim()))
}

fn bullet(line: &str) -> Option<&str> {
    ["- ", "* ", "+ "]
        .into_iter()
        .find_map(|mark| line.trim().strip_prefix(mark))
}

fn unmarked(line: &str) -> &str {
    let line = line.trim();
    heading(line)
        .map(|(_, text)| text)
        .or_else(|| bullet(line))
        .unwrap_or(line)
}

fn plain(text: &str) -> String {
    text.replace(['*', '_'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn job_bullets<'a>(cv: &'a str, job: &str) -> Option<Vec<&'a str>> {
    let mut lines = cv.lines();
    lines.find(|line| heading(line) == Some((3, job)))?;
    Some(
        lines
            .take_while(|line| heading(line).is_none())
            .filter_map(bullet)
            .collect(),
    )
}

fn skills<'a>(text: &'a str, lang: &str) -> Vec<(&'a str, Vec<&'a str>)> {
    let section = if lang == "de" { "Kenntnisse" } else { "Skills" };
    let connector = if lang == "de" { "und" } else { "and" };
    let mut in_skills = false;
    text.lines()
        .filter(|line| {
            if let Some(title) = heading(line) {
                in_skills = title == (2, section);
                return false;
            }
            in_skills && !line.trim().is_empty()
        })
        .map(|line| {
            let line = unmarked(line);
            let (group, items) = line.split_once(':').unwrap_or(("", line));
            let group = group.trim_matches('*').trim();
            let mut items: Vec<_> = items
                .trim_start_matches('*')
                .trim()
                .trim_end_matches('.')
                .split(',')
                .map(str::trim)
                .collect();
            let many = items.len() > 1;
            if let Some(last) = items.pop() {
                if many && last.starts_with(&format!("{connector} ")) {
                    items.push(&last[connector.len() + 1..]);
                } else if let Some((left, right)) = last.split_once(&format!(" {connector} ")) {
                    items.extend([left, right]);
                } else {
                    items.push(last);
                }
            }
            (group, items)
        })
        .collect()
}

fn cv_lines<'a>(text: &'a str, lang: &str) -> impl Iterator<Item = String> + 'a {
    let section = if lang == "de" { "Kenntnisse" } else { "Skills" };
    let mut in_skills = false;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(move |line| {
            if let Some((level, title)) = heading(line) {
                in_skills = level == 2 && title == section;
            } else if in_skills {
                return None; // count each skill separately, not the formatted list
            }
            Some(plain(unmarked(line)))
        })
}

fn score_cv(
    primary: &str,
    rendered: &str,
    lang: &str,
    cv: &CvLabels,
    labels: &PairLabels,
    fail: &mut impl FnMut(&str, String),
) {
    let actual: Vec<_> = cv_lines(rendered, lang).collect();
    for unit in cv_lines(primary, lang).collect::<BTreeSet<_>>() {
        let count = actual.iter().filter(|line| **line == unit).count();
        if count != 1 {
            fail(
                CV_COMPLETENESS,
                format!("{unit:?}: expected once, found {count}"),
            );
        }
    }
    let lines: Vec<_> = rendered.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if let Some((level, title)) = heading(line) {
            let mut section = lines[i + 1..]
                .iter()
                .take_while(|line| !heading(line).is_some_and(|(next, _)| next <= level));
            if !section.any(|line| !line.trim().is_empty() && heading(line).is_none()) {
                fail(CV_INTEGRITY, format!("empty section: {title:?}"));
            }
        }
    }
    for (job, relevant) in &labels.relevant_bullets_by_job {
        let k = relevant.len().min(3);
        if k == 0 {
            continue;
        }
        let first: Vec<_> = job_bullets(rendered, job)
            .unwrap_or_default()
            .into_iter()
            .take(k)
            .collect();
        if first.len() != k
            || first
                .iter()
                .any(|bullet| !relevant.iter().any(|label| plain(label) == plain(bullet)))
        {
            fail(
                BULLET_ORDER,
                format!("{job:?}: first {k} bullets {first:?}; relevant: {relevant:?}"),
            );
        }
    }
    score_skills(rendered, lang, cv, labels, fail);
}

fn score_skills(
    rendered: &str,
    lang: &str,
    cv: &CvLabels,
    labels: &PairLabels,
    fail: &mut impl FnMut(&str, String),
) {
    let actual_skills = skills(rendered, lang);
    let mut saw_irrelevant_group = false;
    for (group, items) in &actual_skills {
        let mut saw_irrelevant_item = false;
        let relevant = labels.relevant_skills.get(*group);
        let relevant_group = relevant.is_some_and(|items| !items.is_empty());
        if relevant_group && saw_irrelevant_group {
            fail(
                SKILLS_ORDER,
                format!("relevant group {group:?} follows an irrelevant group"),
            );
        }
        saw_irrelevant_group |= !relevant_group;
        for item in items {
            if !cv
                .skills
                .get(*group)
                .is_some_and(|known| known.iter().any(|skill| skill == item))
            {
                fail(
                    CV_INTEGRITY,
                    format!("unknown skill in {group:?}: {item:?}"),
                );
            }
            if matches!(item.split_whitespace().next(), Some("and" | "und")) {
                fail(
                    SKILLS_ORDER,
                    format!("connector fragment in {group:?}: {item:?}"),
                );
            }
            let relevant_item =
                relevant.is_some_and(|items| items.iter().any(|skill| skill == item));
            if relevant_item && saw_irrelevant_item {
                fail(
                    SKILLS_ORDER,
                    format!("relevant item {item:?} follows an irrelevant item in {group:?}"),
                );
            }
            saw_irrelevant_item |= !relevant_item;
        }
    }
    for (group, items) in &cv.skills {
        for item in items {
            let count = actual_skills
                .iter()
                .filter(|(name, _)| name == group)
                .flat_map(|(_, items)| items)
                .filter(|skill| plain(skill) == plain(item))
                .count();
            if count != 1 {
                let detail = format!("{group:?} / {item:?}: expected once, found {count}");
                fail(CV_COMPLETENESS, detail.clone());
                fail(SKILLS_ORDER, detail);
            }
        }
    }
}

fn score_letter(
    letter: &str,
    pair: &Pair,
    posting: &PostingLabels,
    cv: &CvLabels,
    labels: &PairLabels,
    prepared: &[(&str, &str)],
    full: bool,
    output: &Output,
    fail: &mut impl FnMut(&str, String),
) {
    let lines: Vec<_> = letter.lines().map(str::trim).collect();
    let salutation = |line: &str| {
        matches!(
            line.trim_end_matches(','),
            "Dear Hiring Team"
                | "Dear Hiring Manager"
                | "Dear Sir or Madam"
                | "Sehr geehrte Damen und Herren"
        )
    };
    let closing = |line: &str| {
        matches!(
            line.trim_end_matches(','),
            "Kind regards" | "Yours faithfully" | "Mit freundlichen Grüßen"
        )
    };
    let body_bounds = lines
        .iter()
        .position(|line| salutation(line))
        .zip(lines.iter().rposition(|line| closing(line)))
        .filter(|(first, last)| first < last);
    let body = body_bounds.map(|(first, last)| &lines[first + 1..last]);
    match body {
        Some(body) => {
            let words = body
                .iter()
                .map(|line| {
                    plain(unmarked(line))
                        .split_whitespace()
                        .filter(|word| word.chars().any(char::is_alphanumeric))
                        .count()
                })
                .sum::<usize>();
            if !(250..=400).contains(&words) {
                fail(
                    LETTER_LENGTH,
                    format!("{words} body words; expected 250–400"),
                );
            }
        }
        None => fail(
            LETTER_LENGTH,
            "cannot locate body between salutation and closing".to_owned(),
        ),
    }
    if let Err(detail) = letter_form(
        &lines,
        body_bounds,
        pair.lang,
        &posting.company,
        &cv.applicant_name,
    ) {
        fail(LETTER_FORM, detail);
    }
    let focus = full.then(|| posting.company_descriptions[pair.lang].as_str());
    let requirement_quotes = score_sources(letter, pair, posting, focus, output, fail);
    let supported: Vec<_> = labels
        .top_requirements
        .iter()
        .filter(|r| !r.accepted_cv_lines.is_empty())
        .collect();
    let uncovered: Vec<_> = supported
        .iter()
        .filter(|req| {
            !req.accepted_cv_lines
                .iter()
                .any(|line| requirement_quotes.contains(&plain(line)))
        })
        .map(|req| req.posting_line.as_str())
        .collect();
    let covered = supported.len() - uncovered.len();
    let minimum = supported.len().min(3);
    if covered < minimum {
        fail(TOP_REQUIREMENTS, format!("covered {covered}; need {minimum}; not covered: {uncovered:?}; requirement quotes: {requirement_quotes:?}"));
    }
    if !prepared.is_empty() {
        let sources = &output.letter.as_ref().unwrap().prepared_paragraphs;
        let body = body.unwrap_or_default().join("\n");
        if sources.len() != prepared.len() {
            fail(
                FULL_CHECK,
                format!(
                    "expected {} prepared sources, found {}",
                    prepared.len(),
                    sources.len()
                ),
            );
        }
        for (id, paragraph) in prepared {
            let matches = sources
                .iter()
                .filter(|entry| entry.title == *id && entry.text == *paragraph)
                .count();
            if matches != 1 || body.matches(*paragraph).count() != 1 {
                fail(
                    FULL_CHECK,
                    format!("{id:?} must appear verbatim once with provenance"),
                );
            }
        }
    }
}

fn score_sources(
    rendered: &str,
    pair: &Pair,
    posting: &PostingLabels,
    focus: Option<&str>,
    output: &Output,
    fail: &mut impl FnMut(&str, String),
) -> BTreeSet<String> {
    let Some(parts) = &output.letter_parts else {
        for check in [LANGUAGE, LETTER_SOURCES, CV_SLOT_REUSE] {
            fail(check, "missing structured letter source records".to_owned());
        }
        return BTreeSet::new();
    };
    let source_lines: BTreeSet<_> = pair.cv.lines().collect();
    let cv_lines: BTreeSet<_> = source_lines.iter().map(|line| unmarked(line)).collect();
    let mut template_lines = BTreeSet::new();
    let wanted_language = if pair.lang == "en" {
        DocumentLanguage::English
    } else {
        DocumentLanguage::German
    };
    let requirements_only = pair
        .posting
        .lines()
        .filter(|line| {
            !posting
                .excluded_posting_lines
                .iter()
                .any(|text| text == line.trim())
        })
        .collect::<Vec<_>>()
        .join("\n");
    let names_in = |text: &str| {
        technologies::mentions(text)
            .into_iter()
            .map(|(_, name)| name)
            .collect::<BTreeSet<_>>()
    };
    let cv_technologies = names_in(pair.cv);
    let posting_technologies = names_in(&requirements_only);
    let mut verify_template = |template: &Template| {
        if template.language != wanted_language {
            fail(LANGUAGE, format!("wrong template language: {template:?}"));
        }
        if let Some(line) = &template.support {
            template_lines.insert(quote_key(unmarked(line)));
            if !source_lines.contains(line.as_str()) {
                fail(
                    LETTER_SOURCES,
                    format!("unsupported {:?} CV status: {line:?}", template.id),
                );
            }
        }
        for slot in &template.slots {
            let valid = match slot {
                Slot::Role(value) => value == &posting.role,
                Slot::Company(value) => value == &posting.company,
                Slot::Date(value) => *value == LETTER_TEST_DATE,
                Slot::Cv { value, line } => {
                    template_lines.insert(quote_key(unmarked(line)));
                    source_lines.contains(line.as_str())
                        && !value.is_empty()
                        && line.contains(value)
                }
                Slot::Description(value) => {
                    let detected = text_language(value);
                    if detected.is_some_and(|detected| detected != wanted_language) {
                        fail(
                            LANGUAGE,
                            format!("wrong Company Description language: {value:?}"),
                        );
                    }
                    focus == Some(value)
                }
                Slot::Technologies(matches) => {
                    (1..=3).contains(&matches.len())
                        && matches
                            .iter()
                            .map(|item| item.name)
                            .collect::<BTreeSet<_>>()
                            .len()
                            == matches.len()
                        && matches.iter().all(|item| {
                            cv_technologies.contains(item.name)
                                && posting_technologies.contains(item.name)
                                && plain(&requirements_only)
                                    .contains(&plain(&item.posting_requirement))
                                && technologies::mentions(&item.posting_requirement).any(
                                    |(span, name)| span == item.posting_span && name == item.name,
                                )
                                && technologies::mentions(pair.cv)
                                    .any(|(span, name)| span == item.cv_span && name == item.name)
                        })
                }
                Slot::Concept { key, label } => include_str!("concepts.txt")
                    .lines()
                    .filter(|line| !line.starts_with('#'))
                    .any(|line| {
                        let mut fields = line.split('|');
                        fields.next().map(|id| id.trim_start_matches('*')) == Some(key)
                            && fields.nth(usize::from(pair.lang == "de")) == Some(label)
                    }),
            };
            if !valid {
                fail(
                    LETTER_SOURCES,
                    format!("unsupported {:?} slot: {slot:?}", template.id),
                );
            }
        }
        template.render()
    };
    let mut blocks: Vec<_> = parts.header.iter().map(&mut verify_template).collect();
    blocks.push(verify_template(&parts.salutation));
    blocks.push(
        parts
            .opening
            .iter()
            .map(&mut verify_template)
            .collect::<Vec<_>>()
            .join(" "),
    );
    let mut quotes = BTreeSet::new();
    let mut requirement_quotes = BTreeSet::new();
    let mut evidence_errors = Vec::new();
    for paragraph in &parts.evidence {
        if let Some(topic) = &paragraph.topic {
            let backed = match (topic.slots.as_slice(), paragraph.lines.first()) {
                ([Slot::Concept { key, .. }], Some(anchor)) => {
                    let key = super::Key::Concept(key);
                    super::meaningful_tokens(&anchor.text).keys.contains(&key)
                        && anchor.requirement.as_ref().is_some_and(|requirement| {
                            super::meaningful_tokens(requirement).keys.contains(&key)
                        })
                }
                _ => false,
            };
            if !backed {
                evidence_errors.push((
                    LETTER_SOURCES,
                    "topic concept is not shared by the requirement and its anchor".to_owned(),
                ));
            }
        }
        let mut words = Vec::new();
        words.extend(paragraph.topic.iter().map(&mut verify_template));
        let lead = verify_template(&paragraph.lead);
        if !lead.is_empty() {
            words.push(lead);
        }
        let mut lines = Vec::new();
        for line in &paragraph.lines {
            let source = quote_key(&line.text);
            if !cv_lines.contains(line.text.as_str()) {
                evidence_errors.push((
                    LETTER_SOURCES,
                    format!("recorded quote not in the CV: {:?}", line.text),
                ));
            }
            if !quotes.insert(source) {
                evidence_errors.push((
                    CV_INTEGRITY,
                    format!("CV line quoted more than once: {:?}", line.text),
                ));
            }
            // Fallback lines quote the CV but are not requirement evidence.
            if line.matched == "requirement" {
                requirement_quotes.insert(plain(&line.text));
            }
            lines.push(line.text.strip_suffix('.').unwrap_or(&line.text));
        }
        if pair.lang == "de" && !lines.is_empty() {
            let text = lines.join("; ");
            words.push(if text.ends_with(['!', '?', '.']) {
                text
            } else {
                format!("{text}.")
            });
        } else if let Some((last, preceding)) = lines.split_last() {
            // Compare literal source wording, allowing only the case of a
            // regular sentence-initial word to differ. In particular "aWS"
            // cannot pass for "AWS", regardless of the production normalizer.
            if !preceding.is_empty() {
                words.push(format!(
                    "{} and",
                    preceding
                        .iter()
                        .map(|line| lower_sentence_start(line))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let last = lower_sentence_start(last);
            words.push(if last.ends_with(['!', '?', '.']) {
                last
            } else {
                format!("{last}.")
            });
        } else {
            evidence_errors.push((
                LETTER_SOURCES,
                "evidence paragraph without a CV source".to_owned(),
            ));
        }
        blocks.push(words.join(" "));
    }
    let mut profile = parts.profile.join("\n");
    if let Some(motivation) = parts
        .motivation
        .as_ref()
        .filter(|_| !parts.profile.is_empty() || !parts.evidence.is_empty())
    {
        if !profile.is_empty() {
            profile.push_str("\n\n");
        }
        profile.push_str(&verify_template(motivation));
    }
    if let Some(paragraph) = &parts.prepared.motivation {
        blocks.push(paragraph.text.clone());
    } else if !profile.is_empty() {
        blocks.push(profile);
    }
    if let Some(paragraph) = &parts.prepared.closing {
        blocks.push(paragraph.text.clone());
    }
    blocks.push(
        parts
            .closing
            .iter()
            .map(&mut verify_template)
            .collect::<Vec<_>>()
            .join(" "),
    );
    blocks.extend(parts.signature.iter().map(verify_template));
    for (check, detail) in evidence_errors {
        fail(check, detail);
    }
    for line in &parts.profile {
        if !source_lines
            .iter()
            .any(|source| source.trim_end() == line.as_str())
        {
            fail(
                LETTER_SOURCES,
                format!("Profile line not in the CV: {line:?}"),
            );
        }
        if !line.trim().is_empty() && quotes.contains(&quote_key(unmarked(line))) {
            fail(
                CV_INTEGRITY,
                format!("CV line reused in the Profile: {line:?}"),
            );
        }
    }
    for line in quotes.intersection(&template_lines) {
        fail(
            CV_SLOT_REUSE,
            format!("CV quote also supplies a template slot: {line:?}"),
        );
    }
    if output
        .letter
        .as_ref()
        .map(|letter| &letter.lines)
        .is_none_or(|lines| {
            !lines
                .iter()
                .eq(parts.evidence.iter().flat_map(|paragraph| &paragraph.lines))
        })
    {
        fail(
            LETTER_SOURCES,
            "historical explanation differs from the evidence paragraphs".to_owned(),
        );
    }
    if format!("{}\n", blocks.join("\n\n")) != rendered {
        fail(
            LETTER_SOURCES,
            "rendered letter differs from its sourced parts".to_owned(),
        );
    }
    requirement_quotes
}

fn lower_sentence_start(line: &str) -> String {
    let word = line
        .split(|ch: char| !ch.is_alphabetic())
        .next()
        .unwrap_or_default();
    let Some(first) = word.chars().next() else {
        return line.into();
    };
    if word.len() > first.len_utf8() && word[first.len_utf8()..].chars().all(char::is_lowercase) {
        format!("{}{}", first.to_lowercase(), &line[first.len_utf8()..])
    } else {
        line.into()
    }
}

fn quote_key(line: &str) -> String {
    plain(line).trim_end_matches('.').to_lowercase()
}

fn letter_form(
    lines: &[&str],
    body_bounds: Option<(usize, usize)>,
    lang: &str,
    company: &str,
    applicant: &str,
) -> Result<(), String> {
    let (salutation, closing) =
        body_bounds.ok_or("missing or out of order: salutation and closing")?;
    let mut header = lines[..salutation].iter().copied();
    let mut require = |name: &str, matches: &dyn Fn(&str) -> bool| {
        header
            .find(|line| matches(line))
            .map(|_| ())
            .ok_or_else(|| format!("missing or out of order: {name}"))
    };
    require("applicant name", &|line| line == applicant)?;
    require("21 November 2026 date", &|line| {
        if lang == "de" {
            line == "21.11.2026"
        } else {
            line == "21 November 2026"
        }
    })?;
    require("company name", &|line| line == company)?;
    let german = lang == "de";
    if german {
        require("DIN subject", &|line| {
            let subject = plain(line);
            subject.starts_with("Bewerbung als ") && !subject.ends_with('.')
        })?;
    } else {
        require("bold UK subject", &|line| {
            line.strip_prefix("**Application for ")
                .and_then(|text| text.strip_suffix("**"))
                .is_some_and(|text| !text.trim().is_empty())
        })?;
    }
    let valid_markers = if german {
        lines[salutation] == "Sehr geehrte Damen und Herren,"
            && lines[closing] == "Mit freundlichen Grüßen"
    } else {
        matches!(
            lines[salutation].trim_end_matches(','),
            "Dear Hiring Manager" | "Dear Sir or Madam"
        ) && lines[closing].trim_end_matches(',') == "Yours faithfully"
    };
    if !valid_markers {
        return Err(format!(
            "unexpected salutation or closing: {:?} / {:?}",
            lines[salutation], lines[closing]
        ));
    }
    if lines[salutation + 1..closing]
        .iter()
        .all(|line| line.is_empty())
    {
        return Err("empty letter body".to_owned());
    }
    let mut footer = lines[closing + 1..].iter().copied();
    if !footer.any(|line| line == applicant) {
        return Err("missing or out of order: signature".to_owned());
    }
    if german && !footer.any(|line| line == "Anlagen") {
        return Err("missing or out of order: Anlagen".to_owned());
    }
    Ok(())
}

fn overlaps(a: &str, b: &str) -> bool {
    fn normalize(text: &str) -> Vec<String> {
        text.split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    let (a, b) = (normalize(a), normalize(b));
    !a.is_empty()
        && !b.is_empty()
        && (a.windows(b.len()).any(|window| window == b)
            || b.windows(a.len()).any(|window| window == a))
}
