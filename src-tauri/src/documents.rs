//! Deterministic document composition.
//!
//! Requirements select and order existing CV lines. Only the cover letter
//! uses fixed patterns, grammatical changes, confirmed company details and
//! verbatim Prepared Paragraphs (ADRs 0011 and 0012).

use crate::sources::PreparedInput;
use crate::storage::{GeneratedDocumentInput, StorageError};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod language;
mod letter;
mod matching;
mod prepared;
#[cfg(test)]
mod scorecard;
mod technologies;

pub(crate) use language::{
    has_german_wording, posting_language, primary_cv_looks_like_other_language, resolve,
    text_language, CvSource, DocumentLanguage, PrimaryCv,
};
use matching::{evidence_tokens, meaningful_tokens, requirement_tokens, Key, Tokens};

#[cfg(test)]
mod matching_tests;

pub(crate) const PROMPT_VERSION: &str = "documents.algorithm.v7";
pub(crate) const CONTRACT_VERSION: &str = "jobfinder.run.v1";
pub(crate) const MODEL: &str = "jobfinder.algorithm";
pub(crate) const EFFORT: &str = "deterministic";
pub(crate) const PROVIDER: &str = "local";
pub(crate) const ENDPOINT: &str = "local";

const COVERAGE_THRESHOLD: f32 = 0.2;
/// The most Matched Technologies the cover letter's opening names.
const LETTER_TECHNOLOGIES: usize = 3;
/// A CV line matches the company phrase when it shares this many distinct
/// tokens with it.
const COMPANY_MATCH_TOKENS: usize = 2;

#[cfg(test)]
const LETTER_TEST_DATE: NaiveDate = NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();

pub(crate) struct Request<'a> {
    pub posting: &'a str,
    pub report: Option<&'a Value>,
    pub kinds: &'a [String],
    pub short_form: bool,
    pub letter_date: NaiveDate,
    /// The panel's Document Language override; `None` follows the posting.
    pub requested_language: Option<DocumentLanguage>,
    /// Confirmed company details (`storage::validate_company_context`).
    pub company: Option<&'a str>,
    pub role: Option<&'a str>,
    /// Completes "{company} ..." in the cover letter.
    pub focus: Option<&'a str>,
    pub source: Option<&'a str>,
    pub source_url: Option<&'a str>,
}

impl Request<'_> {
    fn cv_short_form(&self) -> Option<bool> {
        self.kinds
            .iter()
            .any(|kind| kind == "cv")
            .then_some(self.short_form)
    }
}

pub(crate) struct Output {
    pub documents: Vec<GeneratedDocumentInput>,
    /// How the Primary CV covers each requirement.
    pub coverage: Coverage,
    /// What went into the cover letter; `None` when no letter was composed.
    pub letter: Option<LetterEvidence>,
    /// Structured sources are inspected by the Scorecard, never serialized.
    #[cfg_attr(not(test), allow(dead_code))]
    pub letter_parts: Option<letter::Letter>,
    pub prompt: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LetterEvidence {
    /// `company_match`, `company` (no CV line matched the phrase) or `neutral`.
    pub form: &'static str,
    /// The quoted CV lines in letter order.
    pub lines: Vec<LetterLine>,
    /// CV lines left out to keep the letter within the budget.
    pub dropped: usize,
    /// The Matched Technologies the opening names, in posting order.
    pub technologies: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub applied_rules: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prepared_paragraphs: Vec<prepared::Paragraph>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// How a quoted CV line was selected. Serializes exactly as
/// `"requirement"` or `"fallback"` (the role-matched quoting when no
/// requirement matched), so stored explanations stay compatible.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub(crate) enum MatchedKind {
    #[serde(rename = "requirement")]
    Requirement,
    #[serde(rename = "fallback")]
    Fallback,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LetterLine {
    pub text: String,
    /// The CV entry heading, or the section heading without one.
    pub job: Option<String>,
    /// `Requirement`, or `Fallback` for the role-matched paragraph quoting
    /// an Experience entry when no requirement matched. The count of
    /// requirement-matched lines is the number with
    /// `matched == MatchedKind::Requirement` (equivalently, a non-null
    /// requirement). Legacy stored explanations may carry other values
    /// (such as `company`); those are never requirement-matched.
    pub matched: MatchedKind,
    /// The requirement that contributed most to the line's score.
    pub requirement: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Coverage {
    pub requirements: Vec<CoverageRequirement>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CoverageRequirement {
    pub title: String,
    pub weight: u8,
    pub status: String,
    pub eligible: bool,
    pub evidence: Vec<CoverageEvidence>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CoverageEvidence {
    pub job: Option<String>,
    pub text: String,
}

#[cfg(test)]
pub(crate) fn compose(
    request: &Request<'_>,
    language: DocumentLanguage,
    primary_cv: &PrimaryCv,
    prepared_input: PreparedInput<&[u8]>,
) -> Result<Output, StorageError> {
    compose_with_preferences(request, language, primary_cv, prepared_input, &[])
}

/// `rules` are the active Writing Preferences for the resolved Document Language.
pub(crate) fn compose_with_preferences(
    request: &Request<'_>,
    language: DocumentLanguage,
    primary_cv: &PrimaryCv,
    prepared_input: PreparedInput<&[u8]>,
    rules: &[String],
) -> Result<Output, StorageError> {
    if request.kinds.is_empty() {
        return Err(error("invalid", "At least one document kind is required."));
    }
    let text = primary_cv.text.as_str();
    let has_letter = request.kinds.iter().any(|kind| kind == "cover_letter");
    let cv = parse_cv(text, language);
    let posting_language = posting_language(request.posting);
    let direct_letter = (has_letter && request.report.is_none())
        .then(|| direct_letter_requirements(request.posting, posting_language));
    let requirements = match request.report {
        Some(report) => requirements_from_report(report, posting_language)?,
        // Preserve CV ranking with its existing requirements, but don't
        // block a letter on a duties-only posting the CV path doesn't use.
        None => requirements_from_posting(request.posting, posting_language).or_else(|error| {
            direct_letter
                .as_ref()
                .filter(|requirements| !requirements.is_empty())
                .cloned()
                .ok_or(error)
        })?,
    };
    if !requirements
        .iter()
        .any(|requirement| requirement.eligible && !requirement.tokens.is_empty())
    {
        return Err(error(
            "no_supported_requirements",
            "No supported job requirements were available. Mark at least one requirement as met or partially met, or add a posting with a requirements section.",
        ));
    }
    let matcher = Matcher::new(&cv);
    let (cv_content, coverage) = compose_cv(
        &cv,
        &requirements,
        &matcher,
        request.cv_short_form().unwrap_or(false),
    );
    // Read from the posting's requirement sentences on both paths; the saved
    // report's criteria never name technologies.
    let technologies = if has_letter {
        technologies::matched(&selected_text(request.posting), text, LETTER_TECHNOLOGIES)
    } else {
        Vec::new()
    };
    let mut documents = Vec::with_capacity(request.kinds.len());
    let mut letter_parts = None;
    for kind in request.kinds {
        let content = match kind.as_str() {
            "cv" => cv_content.clone(),
            "cover_letter" => {
                let letter_requirements = direct_letter.as_deref().unwrap_or(&requirements);
                let (prepared, warnings) = prepared::select(
                    prepared_input,
                    language,
                    request.posting,
                    if request.report.is_some() {
                        &requirements
                    } else {
                        &[]
                    },
                    request.company,
                );
                let parts = letter::compose(
                    &cv,
                    letter_requirements,
                    &matcher,
                    request,
                    &technologies,
                    language,
                    prepared,
                    warnings,
                    rules,
                );
                let content = parts.render();
                letter_parts = Some(parts);
                content
            }
            _ => return Err(error("invalid", "Unknown Generated Document kind.")),
        };
        documents.push(GeneratedDocumentInput {
            kind: kind.clone(),
            content,
        });
    }
    let letter = letter_parts.as_ref().map(letter::Letter::explanation);
    let prepared = letter
        .as_ref()
        .map(|letter| prepared_provenance(prepared_input, &letter.prepared_paragraphs));
    let prompt = build_prompt(
        request,
        &primary_cv.path,
        // The text is the snapshot's bytes, checked as UTF-8 and unchanged.
        primary_cv.text.as_bytes(),
        &requirements,
        &coverage,
        letter.as_ref(),
        language,
        prepared,
    );
    Ok(Output {
        documents,
        coverage,
        letter,
        letter_parts,
        prompt,
    })
}

fn error(code: &'static str, message: &'static str) -> StorageError {
    StorageError { code, message }
}

const GERMAN_HEADINGS: &[&str] = &[
    "berufserfahrung",
    "beruflicher werdegang",
    "werdegang",
    "ausbildung",
    "bildung",
    "allgemeine und berufliche bildung",
    "kenntnisse",
    "kompetenzen",
    "fahigkeiten",
    "faehigkeiten",
    "profil",
    "zusammenfassung",
    "sprachen",
    "personliche daten",
    "persoenliche daten",
    "kontakt",
];

const ENGLISH_HEADINGS: &[&str] = &[
    "experience",
    "professional experience",
    "work experience",
    "employment",
    "employment history",
    "education",
    "academic background",
    "skills",
    "technical skills",
    "competencies",
    "core competencies",
    "summary",
    "profile",
    "professional summary",
    "languages",
    "projects",
    "personal projects",
    "certifications",
    "certificates",
];

fn section_headings(text: &str) -> Vec<String> {
    parse_lines(text)
        .into_iter()
        .filter_map(|line| match line {
            Line::Heading(_, value, _) => Some(normalize_heading(&value)),
            _ => None,
        })
        .collect()
}

fn normalize_heading(text: &str) -> String {
    text.trim_matches(|character: char| {
        "#*:!?_-–—".contains(character) || character.is_whitespace()
    })
    .to_lowercase()
    .replace(['-', '–', '—'], " ")
    .replace('’', "'")
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

// ---------------------------------------------------------------------------
// Markdown parsing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Line {
    Heading(u8, String, String),
    Bullet(String, String),
    Text(String),
    Layout(String),
}

impl Line {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Heading(_, text, _) | Self::Bullet(text, _) | Self::Text(text) => {
                Some(text.trim())
            }
            Self::Layout(_) => None,
        }
    }

    fn markdown(&self) -> &str {
        match self {
            Self::Heading(_, _, raw)
            | Self::Bullet(_, raw)
            | Self::Text(raw)
            | Self::Layout(raw) => raw,
        }
    }
}

fn parse_lines(text: &str) -> Vec<Line> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || (line.chars().count() >= 3
                && line
                    .chars()
                    .all(|character| matches!(character, '-' | '*' | '_')))
        {
            lines.push(Line::Layout(raw.to_owned()));
        } else if let Some((level, value)) = markdown_heading(line) {
            let markdown = if line.starts_with('#') {
                raw.to_owned()
            } else {
                format!("## {line}")
            };
            lines.push(Line::Heading(level, value, markdown));
        } else if let Some(value) = bullet(line) {
            lines.push(Line::Bullet(value, raw.to_owned()));
        } else {
            lines.push(Line::Text(raw.to_owned()));
        }
    }
    lines
}

fn markdown_heading(line: &str) -> Option<(u8, String)> {
    let level = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if (1..=6).contains(&level) {
        let rest = line[level..].trim();
        if !rest.is_empty() && line[level..].starts_with(char::is_whitespace) {
            return Some((level as u8, clean_heading(rest)));
        }
    }
    let plain = line.trim().trim_end_matches(':').trim();
    if plain.len() <= 80 && is_section_heading(plain) {
        return Some((2, clean_heading(plain)));
    }
    None
}

fn clean_heading(text: &str) -> String {
    text.trim()
        .trim_matches('*')
        .trim_end_matches(':')
        .trim()
        .to_owned()
}

fn is_section_heading(text: &str) -> bool {
    let normalized = normalize_heading(text);
    ENGLISH_HEADINGS.contains(&normalized.as_str())
        || GERMAN_HEADINGS.contains(&normalized.as_str())
}

fn bullet(line: &str) -> Option<String> {
    for marker in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest.trim().to_owned());
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(rest.trim().to_owned());
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SectionKind {
    Summary,
    Skills,
    Experience,
    Education,
    Languages,
    Projects,
    Certifications,
    Other,
}

struct Cv {
    header: Vec<Line>,
    sections: Vec<Section>,
}

struct Section {
    heading: Line,
    kind: SectionKind,
    content: Content,
}

enum Content {
    Free(Vec<Line>),
    Skills {
        lines: Vec<Line>,
    },
    Entries {
        intro: Vec<Line>,
        entries: Vec<Entry>,
    },
}

struct Entry {
    heading: Option<Line>,
    period: Option<Line>,
    unparsed_german: bool,
    lines: Vec<Line>,
}

struct SkillGroup<'a> {
    prefix: &'a str,
    items: Vec<&'a str>,
    connector: Option<(&'a str, bool)>,
    emphasis: &'a str,
}

fn parse_cv(text: &str, language: DocumentLanguage) -> Cv {
    let lines = parse_lines(text);
    let mut first_section = None;
    let mut seen_name = false;
    for (index, line) in lines.iter().enumerate() {
        if let Line::Heading(level, _, _) = line {
            if *level == 1 && !seen_name {
                seen_name = true;
            } else if *level <= 2 {
                first_section = Some(index);
                break;
            }
        }
    }
    let Some(start) = first_section else {
        return Cv {
            header: lines,
            sections: Vec::new(),
        };
    };
    let header = lines[..start].to_vec();
    let mut sections = Vec::new();
    let mut index = start;
    while index < lines.len() {
        let Line::Heading(_, heading, _) = &lines[index] else {
            index += 1;
            continue;
        };
        let kind = classify_section(heading);
        let content_start = index + 1;
        let mut end = content_start;
        while end < lines.len() {
            if let Line::Heading(level, _, _) = &lines[end] {
                if *level <= 2 {
                    break;
                }
            }
            end += 1;
        }
        let section_lines = &lines[content_start..end];
        let content = if language == DocumentLanguage::German && kind == SectionKind::Experience {
            if normalize_heading(heading) == "berufserfahrung" {
                parse_content(kind, section_lines, true)
            } else {
                Content::Free(section_lines.to_vec())
            }
        } else {
            parse_content(kind, section_lines, false)
        };
        sections.push(Section {
            heading: lines[index].clone(),
            kind,
            content,
        });
        index = end;
    }
    Cv { header, sections }
}

fn classify_section(heading: &str) -> SectionKind {
    let heading = normalize_heading(heading);
    if heading.contains("summary")
        || heading.contains("profile")
        || heading == "profil"
        || heading == "zusammenfassung"
    {
        SectionKind::Summary
    } else if heading.contains("skill")
        || heading.contains("competenc")
        || heading.contains("kenntnis")
        || heading.contains("kompetenz")
        || heading.contains("fahigkeit")
        || heading.contains("faehigkeit")
    {
        SectionKind::Skills
    } else if heading.contains("experience")
        || heading.contains("employment")
        || heading.contains("berufserfahrung")
        || heading.contains("werdegang")
    {
        SectionKind::Experience
    } else if heading.contains("education")
        || heading.contains("academic")
        || heading.contains("ausbildung")
        || heading.contains("bildung")
    {
        SectionKind::Education
    } else if heading.contains("language") || heading.contains("sprachen") {
        SectionKind::Languages
    } else if heading.contains("project") || heading.contains("projekte") {
        SectionKind::Projects
    } else if heading.contains("certification")
        || heading.contains("certificate")
        || heading.contains("zertifikat")
    {
        SectionKind::Certifications
    } else {
        SectionKind::Other
    }
}

fn parse_content(kind: SectionKind, lines: &[Line], german_experience: bool) -> Content {
    match kind {
        SectionKind::Skills => Content::Skills {
            lines: lines.to_vec(),
        },
        SectionKind::Experience | SectionKind::Projects => {
            let mut starts = lines
                .iter()
                .enumerate()
                .filter_map(|(index, line)| matches!(line, Line::Heading(..)).then_some(index))
                .peekable();
            let first = starts.peek().copied().unwrap_or(lines.len());
            let (prelude, _) = lines.split_at(first);
            let mut entries = Vec::new();
            let mut intro = Vec::new();
            if !german_experience
                && (prelude.iter().any(|line| matches!(line, Line::Bullet(..)))
                    || (first == lines.len() && prelude.iter().any(|line| line.text().is_some())))
            {
                entries.push(Entry {
                    heading: None,
                    period: None,
                    unparsed_german: false,
                    lines: prelude.to_vec(),
                });
            } else {
                intro = prelude.to_vec();
            }
            while let Some(start) = starts.next() {
                let end = starts.peek().copied().unwrap_or(lines.len());
                let heading = &lines[start];
                let german_job = german_experience
                    && matches!(heading, Line::Heading(3, title, _) if german_job_heading(title));
                let body = &lines[start + 1..end];
                let period = body.first().filter(|line| {
                    german_job && matches!(line, Line::Text(text) if german_period(text.trim()))
                });
                entries.push(Entry {
                    heading: Some(heading.clone()),
                    period: period.cloned(),
                    unparsed_german: german_experience && !german_job,
                    lines: body[usize::from(period.is_some())..].to_vec(),
                });
            }
            Content::Entries { intro, entries }
        }
        _ => Content::Free(lines.to_vec()),
    }
}

fn german_job_heading(title: &str) -> bool {
    title.split_once(" – ").is_some_and(|(role, employer)| {
        !role.trim().is_empty() && !employer.trim().is_empty() && !employer.contains(" – ")
    })
}

fn german_period(text: &str) -> bool {
    fn month_year(text: &str) -> Option<(u16, u8)> {
        let (month, year) = text.split_once('/')?;
        if month.len() != 2
            || year.len() != 4
            || !month
                .bytes()
                .chain(year.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let (month, year) = (month.parse().ok()?, year.parse().ok()?);
        ((1..=12).contains(&month) && year > 0).then_some((year, month))
    }
    text.split_once(" – ").is_some_and(|(start, end)| {
        month_year(start)
            .is_some_and(|start| end == "heute" || month_year(end).is_some_and(|end| start <= end))
    })
}

fn parse_skill_group(text: &str) -> SkillGroup<'_> {
    const EMPHASIS: &[&str] = &["***", "___", "**", "__", "*", "_"];
    let text = text.trim();
    let colon = text.find(':').filter(|index| {
        *index <= 80 && !text[..*index].contains(',') && !text[..*index].contains("http")
    });
    let (prefix, rest) = colon.map_or(("", text), |index| {
        let mut end = index + 1;
        // The colon can be inside or outside the group's Markdown emphasis.
        for &mark in EMPHASIS {
            if text.starts_with(mark)
                && !text[..index].ends_with(mark)
                && text[end..].starts_with(mark)
            {
                end += mark.len();
                break;
            }
        }
        (&text[..end], text[end..].trim())
    });
    let (emphasis, list) = EMPHASIS
        .iter()
        .find_map(|&mark| {
            let inside = rest.strip_prefix(mark)?.strip_suffix(mark)?;
            (!inside.contains(mark)).then_some((mark, inside))
        })
        .unwrap_or(("", rest));
    let mut connector = None;
    let mut items: Vec<_> = list
        .split([',', ';', '·', '|'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            if let Some((word, tail)) = item.split_once(char::is_whitespace) {
                if word.eq_ignore_ascii_case("and") || word.eq_ignore_ascii_case("und") {
                    connector = Some((word, true));
                    return tail.trim_start();
                }
            }
            item
        })
        .collect();
    // In a comma list without a serial comma, the final item contains the
    // connector. Prefer the rightmost one; other items can contain phrases.
    if connector.is_none() {
        if let Some(last) = items.last_mut() {
            if let Some((index, marker)) = [" and ", " und "]
                .into_iter()
                .filter_map(|marker| last.rfind(marker).map(|index| (index, marker)))
                .max_by_key(|(index, _)| *index)
            {
                let right = last[index + marker.len()..].trim();
                connector = Some((marker.trim(), false));
                *last = last[..index].trim();
                items.push(right);
            }
        }
    }
    // Do not put a list boundary inside a formatted item, link or qualifier.
    // Without an unambiguous split, rank the original text as one item.
    if items.iter().any(|item| {
        item.matches("**").count() % 2 != 0
            || item.matches("__").count() % 2 != 0
            || item.matches('`').count() % 2 != 0
            || item.matches('[').count() != item.matches(']').count()
            || item.matches('(').count() != item.matches(')').count()
            || (item.starts_with('*') != item.ends_with('*'))
    }) {
        return SkillGroup {
            prefix,
            items: vec![rest],
            connector: None,
            emphasis: "",
        };
    }
    SkillGroup {
        prefix,
        items,
        connector,
        emphasis,
    }
}

// ---------------------------------------------------------------------------
// Requirements
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Requirement {
    title: String,
    weight: u8,
    status: String,
    eligible: bool,
    multiplier: f32,
    tokens: Tokens,
}

fn requirements_from_report(
    report: &Value,
    language: Option<DocumentLanguage>,
) -> Result<Vec<Requirement>, StorageError> {
    let criteria = report
        .get("criteria")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            error(
            "invalid_report",
            "The accepted report's criteria could not be read. Reload the Evaluation and retry.",
        )
        })?;
    let mut requirements = Vec::new();
    for criterion in criteria {
        let title = criterion
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if title.is_empty() {
            continue;
        }
        let weight = criterion
            .get("weight")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .min(100) as u8;
        let status = criterion
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        let eligible = matches!(status.as_str(), "meets" | "partially_meets");
        let multiplier = match status.as_str() {
            "meets" => 1.0,
            "partially_meets" => 0.65,
            _ => 0.0,
        };
        requirements.push(Requirement {
            title: title.to_owned(),
            weight,
            status,
            eligible,
            multiplier,
            tokens: requirement_tokens(title, language),
        });
    }
    if requirements.is_empty() {
        return Err(error(
            "invalid_report",
            "The accepted report has no Criteria. Reload the Evaluation and retry.",
        ));
    }
    Ok(requirements)
}

/// The requirement sentences the direct-draft filter selects from the posting,
/// one per line, also used to find Matched Technologies for saved letters.
fn selected_text(posting: &str) -> String {
    crate::evaluation::filter::direct_requirements(posting)
        .into_iter()
        .map(|requirement| requirement.text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn direct_letter_requirements(
    posting: &str,
    language: Option<DocumentLanguage>,
) -> Vec<Requirement> {
    use crate::evaluation::filter;
    filter::direct_requirements(posting)
        .into_iter()
        .map(|candidate| Requirement {
            weight: filter::direct_weight(&candidate),
            tokens: requirement_tokens(&candidate.text, language),
            title: candidate.text,
            status: "direct".into(),
            eligible: true,
            multiplier: 1.0,
        })
        .collect()
}

fn requirements_from_posting(
    posting: &str,
    language: Option<DocumentLanguage>,
) -> Result<Vec<Requirement>, StorageError> {
    // Without a Run report nothing classifies the posting afterwards, so the CV
    // selects lines as strictly as the direct letter.
    let selected = crate::evaluation::filter::direct_requirements(posting);
    if selected.is_empty() {
        return Err(error(
            "no_requirements",
            "No job requirements were found in the posting. Add a posting with a requirements or qualifications section.",
        ));
    }
    Ok(selected
        .into_iter()
        .map(|requirement| {
            let weight = direct_weight(&requirement.heading);
            let tokens = requirement_tokens(&requirement.text, language);
            Requirement {
                title: requirement.text,
                weight,
                status: "direct".into(),
                eligible: true,
                multiplier: 1.0,
                tokens,
            }
        })
        .collect())
}

fn direct_weight(heading: &str) -> u8 {
    let heading = normalize_heading(heading);
    if heading.contains("nice to have")
        || heading.contains("preferred")
        || heading.contains("bonus")
        || heading.contains("optional")
        || heading.contains("wunschenswert")
        || heading.contains("wünschenswert")
        || heading.contains("von vorteil")
        || heading.contains("plus")
    {
        1
    } else if heading.contains("required")
        || heading.contains("must have")
        || heading.contains("minimum")
        || heading.contains("essential")
        || heading.contains("requirements")
        || heading.contains("qualifications")
        || heading.contains("anforderungen")
        || heading.contains("voraussetzungen")
    {
        3
    } else {
        2
    }
}

// ---------------------------------------------------------------------------
// Token matching
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Matcher {
    document_frequency: BTreeMap<Key, usize>,
    blocks: usize,
}

impl Matcher {
    fn new(cv: &Cv) -> Self {
        let mut matcher = Self::default();
        for block in cv_blocks(cv) {
            let tokens = evidence_tokens(&block);
            if tokens.is_empty() {
                continue;
            }
            matcher.blocks += 1;
            for token in tokens.keys {
                *matcher.document_frequency.entry(token).or_default() += 1;
            }
        }
        matcher
    }

    fn weight(&self, token: &Key) -> f32 {
        self.document_frequency
            .get(token)
            .map_or(1.0, |&frequency| {
                ((self.blocks as f32 + 1.0) / (frequency as f32 + 1.0)).ln() + 1.0
            })
    }

    /// An accepted match's weighted distinct-key coverage, including partial
    /// exact matches. Ineligible Criteria never supply evidence.
    fn coverage(&self, requirement: &Requirement, tokens: &Tokens) -> Option<f32> {
        self.overlap(requirement, tokens)
            .and_then(|(coverage, accepted)| accepted.then_some(coverage))
    }

    /// Weighted distinct-key coverage of any shared key, and whether it is
    /// strong enough to count as Evidence.
    fn overlap(&self, requirement: &Requirement, tokens: &Tokens) -> Option<(f32, bool)> {
        if !requirement.eligible {
            return None;
        }
        let required = &requirement.tokens;
        let mut hits = required.keys.intersection(&tokens.keys);
        let first = hits.next()?;
        let (count, matched, exact) = hits.fold(
            (1, self.weight(first), required.exact_match(first, tokens)),
            |(count, weight, exact), key| {
                (
                    count + 1,
                    weight + self.weight(key),
                    exact || required.exact_match(key, tokens),
                )
            },
        );
        let total: f32 = required.keys.iter().map(|key| self.weight(key)).sum();
        let coverage = matched / total;
        let accepted =
            required.is_standalone() || exact || (count >= 2 && coverage >= COVERAGE_THRESHOLD);
        Some((coverage, accepted))
    }
}

fn cv_blocks(cv: &Cv) -> Vec<String> {
    let mut blocks = Vec::new();
    collect_line_text(&cv.header, &mut blocks);
    for section in &cv.sections {
        match &section.content {
            Content::Free(lines) => collect_line_text(lines, &mut blocks),
            Content::Skills { lines } => {
                for line in lines {
                    match line {
                        Line::Bullet(text, _) | Line::Text(text) => {
                            blocks.extend(
                                parse_skill_group(text).items.into_iter().map(str::to_owned),
                            );
                        }
                        _ => collect_line_text(std::slice::from_ref(line), &mut blocks),
                    }
                }
            }
            Content::Entries { intro, entries } => {
                collect_line_text(intro, &mut blocks);
                for entry in entries {
                    collect_line_text(&entry.lines, &mut blocks);
                }
            }
        }
    }
    blocks
}

fn collect_line_text(lines: &[Line], blocks: &mut Vec<String>) {
    blocks.extend(lines.iter().filter_map(Line::text).map(str::to_owned));
}

// ---------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Rank {
    score: f32,
    matched: bool,
    /// Weighted overlap too weak to be Evidence.
    partial: f32,
}

impl Rank {
    fn strongest_first(&self, other: &Self) -> std::cmp::Ordering {
        other
            .matched
            .cmp(&self.matched)
            .then_with(|| other.score.total_cmp(&self.score))
    }

    /// Skills are short labels, so an item sharing a key with a requirement
    /// moves ahead of one sharing nothing, though neither counts as Evidence.
    /// Bullets keep their original order instead.
    fn closest_first(&self, other: &Self) -> std::cmp::Ordering {
        self.strongest_first(other)
            .then_with(|| other.partial.total_cmp(&self.partial))
    }
}

fn compose_cv(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    short_form: bool,
) -> (String, Coverage) {
    let mut coverage = Coverage {
        requirements: requirements
            .iter()
            .map(|requirement| CoverageRequirement {
                title: requirement.title.clone(),
                weight: requirement.weight,
                status: requirement.status.clone(),
                eligible: requirement.eligible,
                evidence: Vec::new(),
            })
            .collect(),
    };
    let mut rank_and_record = |text: &str, job: Option<&str>| {
        let (rank, matches) = score_block(requirements, matcher, &evidence_tokens(text));
        for requirement in matches {
            add_evidence(&mut coverage, requirement, job.map(str::to_owned), text);
        }
        rank
    };
    let mut blocks = vec![render_lines(&cv.header)];
    for section in &cv.sections {
        let section_title = section.heading.text();
        let content = match &section.content {
            Content::Free(lines) => {
                for text in lines.iter().filter_map(Line::text) {
                    rank_and_record(text, section_title);
                }
                render_lines(lines)
            }
            Content::Skills { lines } => render_skills(lines, &mut rank_and_record, short_form),
            Content::Entries { intro, entries } => {
                let is_project = section.kind == SectionKind::Projects;
                let mut ranked: Vec<_> = entries
                    .iter()
                    .filter_map(|entry| {
                        render_entry(
                            entry,
                            section_title,
                            &mut rank_and_record,
                            short_form,
                            is_project,
                        )
                    })
                    .collect();
                if is_project {
                    ranked.sort_by(|(left, _), (right, _)| left.strongest_first(right));
                }
                std::iter::once(render_lines(intro))
                    .chain(ranked.into_iter().map(|(_, rendered)| rendered))
                    .filter(|text| !text.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            }
        };
        let heading = section.heading.markdown();
        if content.trim().is_empty() {
            if !short_form || !matches!(section.kind, SectionKind::Skills | SectionKind::Projects) {
                blocks.push(heading.to_owned());
            }
        } else {
            blocks.push(format!("{heading}\n\n{}", content.trim_matches('\n')));
        }
    }
    blocks.retain(|block| !block.trim().is_empty());
    (
        format!(
            "{}\n",
            blocks
                .iter()
                .map(|block| block.trim_matches('\n'))
                .collect::<Vec<_>>()
                .join("\n\n")
        ),
        coverage,
    )
}

fn render_skills(
    lines: &[Line],
    rank_and_record: &mut impl FnMut(&str, Option<&str>) -> Rank,
    short_form: bool,
) -> String {
    let is_group = |line: &Line| matches!(line, Line::Bullet(..) | Line::Text(_));
    let mut ranked: Vec<_> = lines
        .iter()
        .filter(|line| is_group(line))
        .filter_map(|line| {
            let group = parse_skill_group(line.text().unwrap_or_default());
            let mut items: Vec<_> = group
                .items
                .iter()
                .map(|&item| (rank_and_record(item, None), item))
                .collect();
            if short_form {
                items.retain(|(rank, _)| rank.matched);
                if items.is_empty() {
                    return None;
                }
            }
            items.sort_by(|(left, _), (right, _)| left.closest_first(right));
            let rank = items.first().map_or(Rank::default(), |(rank, _)| *rank);
            let original = line.markdown();
            // Leave untouched groups byte-for-byte intact, including punctuation.
            if items.iter().map(|(_, item)| *item).eq(group.items) {
                return Some((rank, original.to_owned()));
            }
            let marker = match line {
                Line::Bullet(text, _) => original
                    .split_once(text.as_str())
                    .map_or("- ", |(marker, _)| marker),
                _ => "",
            };
            let mut rebuilt = format!("{marker}{}", group.prefix);
            if !group.prefix.is_empty() && !items.is_empty() {
                rebuilt.push(' ');
            }
            rebuilt.push_str(group.emphasis);
            for (index, (_, item)) in items.iter().enumerate() {
                if index > 0 {
                    if let Some((connector, serial)) =
                        group.connector.filter(|_| index == items.len() - 1)
                    {
                        if serial && index > 1 {
                            rebuilt.push(',');
                        }
                        rebuilt.push_str(&format!(" {connector} "));
                    } else {
                        rebuilt.push_str(", ");
                    }
                }
                rebuilt.push_str(item);
            }
            rebuilt.push_str(group.emphasis);
            Some((rank, rebuilt))
        })
        .collect();
    ranked.sort_by(|(left, _), (right, _)| left.closest_first(right));
    let mut ranked = ranked.into_iter().map(|(_, line)| line);
    lines
        .iter()
        .filter_map(|line| {
            if is_group(line) {
                ranked.next()
            } else {
                Some(line.markdown().to_owned())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_entry(
    entry: &Entry,
    section_title: Option<&str>,
    rank_and_record: &mut impl FnMut(&str, Option<&str>) -> Rank,
    short_form: bool,
    is_project: bool,
) -> Option<(Rank, String)> {
    if entry.unparsed_german {
        let rendered = entry
            .heading
            .iter()
            .chain(&entry.lines)
            .map(Line::markdown)
            .collect::<Vec<_>>()
            .join("\n");
        return Some((Rank::default(), rendered.trim_matches('\n').to_owned()));
    }
    let job = entry
        .heading
        .as_ref()
        .and_then(Line::text)
        .or(section_title);
    let mut bullet_slots = Vec::new();
    let mut bullets = Vec::new();
    let mut index = 0;
    while index < entry.lines.len() {
        let Line::Bullet(text, raw) = &entry.lines[index] else {
            index += 1;
            continue;
        };
        let start = index;
        let indent = raw.len() - raw.trim_start().len();
        let mut rank = rank_and_record(text, job);
        index += 1;
        // An indented continuation or nested list belongs to its parent bullet
        // and must move with it, not acquire a different parent when reordered.
        while let Some(line) = entry.lines.get(index) {
            let markdown = line.markdown();
            if markdown.trim().is_empty() || markdown.len() - markdown.trim_start().len() <= indent
            {
                break;
            }
            if let Some(text) = line.text() {
                let candidate = rank_and_record(text, job);
                if candidate.strongest_first(&rank).is_lt() {
                    rank = candidate;
                }
            }
            index += 1;
        }
        bullet_slots.push(start..index);
        bullets.push((rank, &entry.lines[start..index]));
    }
    bullets.sort_by(|(left, _), (right, _)| left.strongest_first(right));
    let rank = bullets.first().map_or(Rank::default(), |(rank, _)| *rank);
    if short_form {
        if rank.matched {
            bullets.retain(|(rank, _)| rank.matched);
        } else if is_project {
            return None;
        } else {
            bullets.truncate(1);
        }
    }
    let mut rendered = Vec::new();
    rendered.extend(entry.heading.iter());
    rendered.extend(entry.period.iter());
    let mut reordered = bullets.into_iter().map(|(_, lines)| lines);
    let mut last = 0;
    for slot in bullet_slots {
        rendered.extend(&entry.lines[last..slot.start]);
        if let Some(bullet) = reordered.next() {
            rendered.extend(bullet);
        }
        last = slot.end;
    }
    rendered.extend(&entry.lines[last..]);
    let rendered = rendered
        .into_iter()
        .map(Line::markdown)
        .collect::<Vec<_>>()
        .join("\n");
    Some((rank, rendered.trim_matches('\n').to_owned()))
}

fn score_block(
    requirements: &[Requirement],
    matcher: &Matcher,
    tokens: &Tokens,
) -> (Rank, Vec<usize>) {
    let mut rank = Rank::default();
    let mut matches = Vec::new();
    for (index, requirement) in requirements.iter().enumerate() {
        let Some((coverage, accepted)) = matcher.overlap(requirement, tokens) else {
            continue;
        };
        let contribution = requirement.weight as f32 * requirement.multiplier * coverage;
        if accepted {
            rank.score += contribution;
            matches.push(index);
        } else {
            rank.partial += contribution;
        }
    }
    rank.matched = !matches.is_empty();
    (rank, matches)
}

fn add_evidence(coverage: &mut Coverage, requirement: usize, job: Option<String>, text: &str) {
    let Some(entry) = coverage.requirements.get_mut(requirement) else {
        return;
    };
    if entry
        .evidence
        .iter()
        .any(|evidence| evidence.job == job && evidence.text == text)
    {
        return;
    }
    entry.evidence.push(CoverageEvidence {
        job,
        text: text.to_owned(),
    });
}

fn render_lines(lines: &[Line]) -> String {
    lines
        .iter()
        .map(Line::markdown)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A company name that opens a paragraph would start an ordered list when it
/// begins like one ("1. FC Example"); the marker is escaped so it stays text.
fn paragraph_start(company: &str) -> String {
    let digits = company.chars().take_while(char::is_ascii_digit).count();
    let mut rest = company[digits..].chars();
    match (digits, rest.next(), rest.next()) {
        (1..=9, Some(marker @ ('.' | ')')), None | Some(' ')) => {
            format!("{}\\{marker}{}", &company[..digits], &company[digits + 1..])
        }
        _ => company.to_owned(),
    }
}

/// The Experience and Projects bullets in CV order, with the entry they belong
/// to. These are the only lines a cover letter quotes.
fn letter_bullets(cv: &Cv) -> Vec<(Option<String>, &str, Option<&Entry>)> {
    let mut bullets = Vec::new();
    for section in &cv.sections {
        if !matches!(
            section.kind,
            SectionKind::Experience | SectionKind::Projects
        ) {
            continue;
        }
        if let Content::Entries { entries, .. } = &section.content {
            for entry in entries {
                let job = entry
                    .heading
                    .as_ref()
                    .and_then(Line::text)
                    .or_else(|| section.heading.text())
                    .map(str::to_owned);
                let mut began_bullets = false;
                let mut associated = section.kind == SectionKind::Experience;
                for line in &entry.lines {
                    if let Line::Bullet(bullet, _) = line {
                        began_bullets = true;
                        bullets.push((job.clone(), bullet.as_str(), associated.then_some(entry)));
                    } else if began_bullets && matches!(line, Line::Text(..)) {
                        associated = false;
                    }
                }
            }
        }
    }
    bullets
}

impl Cv {
    fn name(&self) -> Option<(&str, &str)> {
        for line in &self.header {
            if let Line::Heading(1, value, _) = line {
                let value = value.trim();
                if !value.is_empty() {
                    return Some((value, line.markdown()));
                }
            }
        }
        self.header.iter().find_map(|line| match line {
            Line::Text(value)
                if !value.contains('@') && !value.contains("http") && !value.contains(':') =>
            {
                Some((value.trim(), line.markdown()))
            }
            _ => None,
        })
    }
}

// ---------------------------------------------------------------------------
// Provenance
// ---------------------------------------------------------------------------

// Eight distinct prompt inputs; bundling them would churn every caller for no behavior gain.
#[allow(clippy::too_many_arguments)]
fn build_prompt(
    request: &Request<'_>,
    path: &str,
    bytes: &[u8],
    requirements: &[Requirement],
    coverage: &Coverage,
    letter: Option<&LetterEvidence>,
    language: DocumentLanguage,
    prepared: Option<Value>,
) -> String {
    let criteria = requirements
        .iter()
        .map(|requirement| {
            json!({
                "title": requirement.title,
                "weight": requirement.weight,
                "status": requirement.status,
                "eligible": requirement.eligible,
            })
        })
        .collect::<Vec<_>>();
    let coverage_counts = coverage
        .requirements
        .iter()
        .map(|requirement| {
            json!({
                "title": requirement.title,
                "evidenceCount": requirement.evidence.len(),
            })
        })
        .collect::<Vec<_>>();
    json!({
        "version": PROMPT_VERSION,
        "origin": origin(request),
        "kinds": request.kinds,
        "shortForm": request.cv_short_form(),
        "documentLanguage": language,
        "requestedLanguage": request.requested_language,
        "postingLanguage": posting_language(request.posting),
        "preparedParagraphs": prepared,
        "primaryCv": path,
        "bytes": bytes.len(),
        "fingerprint": format!("fnv1a64:{:016x}", fingerprint(bytes)),
        "criteria": criteria,
        "coverage": coverage_counts,
        "company": request.company,
        "role": request.role,
        "focus": request.focus,
        "source": request.source,
        "sourceUrl": request.source_url,
        "technologies": letter.map_or(&[][..], |letter| letter.technologies.as_slice()),
        "appliedRules": letter.map_or(&[][..], |letter| letter.applied_rules.as_slice()),
    })
    .to_string()
}

/// The provenance record of a generation that failed before `compose` could
/// build its prompt, so the failed Run still records what was requested,
/// including the confirmed company details.
pub(crate) fn failure_prompt(request: &Request<'_>, language: DocumentLanguage) -> String {
    json!({
        "version": PROMPT_VERSION,
        "origin": origin(request),
        "kinds": request.kinds,
        "shortForm": request.cv_short_form(),
        "documentLanguage": language,
        "requestedLanguage": request.requested_language,
        "postingLanguage": posting_language(request.posting),
        "company": request.company,
        "role": request.role,
        "focus": request.focus,
        "source": request.source,
        "sourceUrl": request.source_url,
    })
    .to_string()
}

/// What a cover letter's Run records about the Prepared Paragraphs file:
/// whether it was captured, which bytes, and which titles the letter used.
fn prepared_provenance(input: PreparedInput<&[u8]>, selected: &[prepared::Paragraph]) -> Value {
    let titles: Vec<_> = selected.iter().map(|paragraph| &paragraph.title).collect();
    match input {
        PreparedInput::NotConfigured => json!({"status": "not_configured"}),
        PreparedInput::Unavailable => json!({"status": "unavailable"}),
        PreparedInput::Captured(bytes) => json!({
            "status": "captured",
            "bytes": bytes.len(),
            "fingerprint": format!("fnv1a64:{:016x}", fingerprint(bytes)),
            "selected": titles,
        }),
    }
}

fn origin(request: &Request<'_>) -> &'static str {
    if request.report.is_some() {
        "evaluation"
    } else {
        "direct"
    }
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use letter::{
        COMBINE_EDUCATION, EXPAND_MOTIVATION, FIRST_PERSON_PROFILE, OMIT_COMPANY_DESCRIPTION,
        OMIT_EDUCATION, OMIT_ENCLOSURE, OMIT_PROFILE, OMIT_TECHNOLOGY_MATCH,
    };

    const CV: &str = r#"# Alex Example
- alex@example.com
- [GitHub](https://github.com/example)

## Summary

Frontend developer with experience building React and TypeScript applications.

## Skills

- **Frontend**: React, TypeScript, Next.js, HTML, CSS
- **Quality**: Unit tests, TDD, ESLint
- **DevOps**: Docker, GitHub Actions, CI/CD

## Experience

### Frontend Developer - Acme
**2023 - 2025**
**Berlin, Germany**

- Built reusable React and TypeScript components for a customer portal.
- Integrated REST APIs into backend microservices.
- Wrote Playwright end-to-end tests.
- Managed stakeholder workshops.

### Business Analyst - Beta
**2020 - 2022**

- Analysed sales data with SQL.
- Presented findings to executives.

## Education

### BSc Computer Science - Example University
**2016 - 2020**

## Languages

- **English**: C2
"#;
    // List the testing methods this fixture actually supplies; generic testing,
    // automated testing, TDD and end-to-end testing are not interchangeable.
    const API_AND_TESTING: &str =
        "Experience with REST APIs, unit tests, TDD and end-to-end testing";

    fn report() -> Value {
        json!({
            "criteria": [
                {
                    "title": "Experience building React applications with TypeScript",
                    "weight": 50,
                    "status": "meets",
                    "rationale": "",
                    "evidence": []
                },
                {
                    "title": API_AND_TESTING,
                    "weight": 30,
                    "status": "partially_meets",
                    "rationale": "",
                    "evidence": []
                },
                {
                    "title": "Kubernetes",
                    "weight": 20,
                    "status": "misses",
                    "rationale": "",
                    "evidence": []
                }
            ]
        })
    }

    /// A Primary CV as the resolver hands it to composition.
    fn resolved_cv(path: &str, text: &str) -> PrimaryCv {
        PrimaryCv {
            path: path.to_owned(),
            text: text.to_owned(),
        }
    }

    /// Compose in English from `cv` without Prepared Paragraphs.
    fn compose_english(
        request: &Request<'_>,
        path: &str,
        cv: &str,
    ) -> Result<Output, StorageError> {
        compose(
            request,
            DocumentLanguage::English,
            &resolved_cv(path, cv),
            PreparedInput::NotConfigured,
        )
    }

    fn assert_no_line_ends_with_whitespace(content: &str) {
        for line in content.lines() {
            assert_eq!(line, line.trim_end(), "line ends with whitespace: {line:?}");
        }
    }

    fn compose_with(report: &Value, kinds: &[&str]) -> Output {
        compose_with_posting(
            report,
            kinds,
            "Requirements:\nReact and TypeScript\nREST APIs and automated tests",
        )
    }

    fn compose_with_posting(report: &Value, kinds: &[&str], posting: &str) -> Output {
        let kinds = kinds
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<Vec<_>>();
        compose_english(
            &Request {
                posting,
                report: Some(report),
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: Some("Acme"),
                role: Some("Frontend Developer"),
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            CV,
        )
        .unwrap()
    }

    #[test]
    fn full_cv_preserves_content_and_prioritizes_evidence_in_both_origins() {
        let primary = "# Alex Example\n\n## Languages\n\nEnglish: C2\n\n## Skills\n\n\
            - **Other:** Excel, Word\n- **Backend:** Python, Rust, and SQL\n\
            - **Web:** CSS, HTML und React\n- **Platforms:** Docker und Podman\n\
            - **Stack:** **Bash and Rust**\n\n\
            ## Projects\n\n### Gallery\n- Curated photographs.\n\
            ### Tooling\n- Documented usage.\n- Shipped Rust tools.\n\
            ### Dashboard\n- Built React dashboards.\n- Wrote a guide.\n\n\
            ## Experience\n\n### Engineer\n2024–present\n\
            - Wrote a handbook.\n  Included an inventory appendix.\n- Shipped Rust tools.\n- Built React dashboards.\n\
            ### Assistant\n2023–2024\n- Filed receipts.\n- Booked appointments.\n\n\
            ## Profile\n\nMaking software useful.\n\n## Education\n\n#### College\nBSc Computing.\n\n\
            ## Certifications\n\n**First Aid**\n\n## Volunteering:\n\n- Ran a workshop.\n";
        let expected = [
            "# Alex Example",
            "## Languages",
            "English: C2",
            "## Skills",
            "- **Web:** React, CSS und HTML",
            "- **Backend:** Rust, Python, and SQL",
            "- **Stack:** **Rust and Bash**",
            "- **Other:** Excel, Word",
            "- **Platforms:** Docker und Podman",
            "## Projects",
            "### Dashboard",
            "- Built React dashboards.",
            "- Wrote a guide.",
            "### Tooling",
            "- Shipped Rust tools.",
            "- Documented usage.",
            "### Gallery",
            "- Curated photographs.",
            "## Experience",
            "### Engineer",
            "2024–present",
            "- Built React dashboards.",
            "- Shipped Rust tools.",
            "- Wrote a handbook.",
            "  Included an inventory appendix.",
            "### Assistant",
            "2023–2024",
            "- Filed receipts.",
            "- Booked appointments.",
            "## Profile",
            "Making software useful.",
            "## Education",
            "#### College",
            "BSc Computing.",
            "## Certifications",
            "**First Aid**",
            "## Volunteering:",
            "- Ran a workshop.",
        ];
        let report = json!({"criteria": [
            {"title": "Rust", "weight": 1, "status": "meets"},
            {"title": "React", "weight": 3, "status": "meets"}
        ]});
        for report in [None, Some(&report)] {
            let output = compose_english(
                &Request {
                    posting: "Required:\n- React\n\nPreferred:\n- Rust",
                    report,
                    kinds: &["cv".into()],
                    short_form: false,
                    letter_date: LETTER_TEST_DATE,
                    requested_language: None,
                    company: None,
                    role: None,
                    focus: None,
                    source: None,
                    source_url: None,
                },
                "cv.md",
                primary,
            )
            .unwrap();
            let lines: Vec<_> = output.documents[0]
                .content
                .lines()
                .filter(|line| !line.is_empty())
                .collect();
            assert_eq!(lines, expected, "saved = {}", report.is_some());
        }
    }

    #[test]
    fn short_form_only_cuts_unmatched_content_and_has_no_bullet_cap() {
        let primary = "# Alex Example\n\n## Profile\nMy original profile.\n\n\
            ## Experience\n\n### Engineer\n2024–present\n\
            - Rust one.\n- Filed documents.\n- Rust two.\n- Rust three.\n- Rust four.\n\
            - Rust five.\n- Rust six.\n- Rust seven.\n\
            ### Clerk\n2023–2024\n- Checked invoices.\n- Filed receipts.\n\
            ### Trainee\n2022–2023\nTrained in inventory.\n\
            ## Projects\n### Gallery\n- Curated photos.\n### CLI\n- Shipped Rust tooling.\n- Wrote a manual.\n\
            ## Skills\n- **Other:** Word, Excel\n- **Backend:** Python, Rust and SQL\n\
            ## Education\nBSc Computing.\n## Languages\nEnglish: C2\n## Other\nVolunteered at a shelter.\n";
        let requirements =
            json!({"criteria": [{"title": "Rust", "weight": 100, "status": "meets"}]});
        let expected = [
            "# Alex Example",
            "## Profile",
            "My original profile.",
            "## Experience",
            "### Engineer",
            "2024–present",
            "- Rust one.",
            "- Rust two.",
            "- Rust three.",
            "- Rust four.",
            "- Rust five.",
            "- Rust six.",
            "- Rust seven.",
            "### Clerk",
            "2023–2024",
            "- Checked invoices.",
            "### Trainee",
            "2022–2023",
            "Trained in inventory.",
            "## Projects",
            "### CLI",
            "- Shipped Rust tooling.",
            "## Skills",
            "- **Backend:** Rust",
            "## Education",
            "BSc Computing.",
            "## Languages",
            "English: C2",
            "## Other",
            "Volunteered at a shelter.",
        ];
        for report in [None, Some(&requirements)] {
            let request = Request {
                posting: "Requirements:\nRust",
                report,
                kinds: &["cv".into(), "cover_letter".into()],
                short_form: true,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            };
            let short = compose_english(&request, "cv.md", primary).unwrap();
            let lines: Vec<_> = short.documents[0]
                .content
                .lines()
                .filter(|line| !line.is_empty())
                .collect();
            assert_eq!(lines, expected);
            let full = compose_english(
                &Request {
                    short_form: false,
                    letter_date: LETTER_TEST_DATE,
                    requested_language: None,
                    ..request
                },
                "cv.md",
                primary,
            )
            .unwrap();
            assert_eq!(short.documents[1].content, full.documents[1].content);
            assert_eq!(short.coverage, full.coverage);
            let prompt: Value = serde_json::from_str(&short.prompt).unwrap();
            assert_eq!(prompt["shortForm"], true);
            let prompt: Value = serde_json::from_str(&full.prompt).unwrap();
            assert_eq!(prompt["shortForm"], false);
        }
    }

    #[test]
    fn selects_existing_bullets_and_never_copies_requirements() {
        let output = compose_with(&report(), &["cv"]);
        let cv = &output.documents[0].content;
        assert!(cv.contains("Built reusable React and TypeScript components"));
        assert!(cv.contains("Integrated REST APIs"));
        assert!(cv.contains("Wrote Playwright end-to-end tests"));
        assert!(cv.contains("Managed stakeholder workshops"));
        assert!(!cv.contains("Experience building React applications"));
        assert!(!cv.contains("Kubernetes"));
        assert!(cv.contains("### Frontend Developer - Acme"));
        assert!(
            cv.contains("### Business Analyst - Beta"),
            "employment history stays visible"
        );
        assert!(
            cv.contains("Analysed sales data with SQL"),
            "a job with no match stays in full"
        );
        assert!(cv.contains("Presented findings to executives"));
        assert!(!cv.contains(API_AND_TESTING));
    }

    #[test]
    fn coverage_marks_gaps_and_evidence() {
        let output = compose_with(&report(), &["cv"]);
        let coverage = &output.coverage.requirements;
        assert_eq!(coverage.len(), 3);
        assert!(coverage[0].eligible);
        assert!(!coverage[0].evidence.is_empty());
        assert!(coverage[1].eligible);
        assert!(!coverage[1].evidence.is_empty());
        assert!(!coverage[2].eligible);
        assert!(coverage[2].evidence.is_empty(), "Kubernetes is a gap");
        assert!(coverage[0]
            .evidence
            .iter()
            .any(|evidence| evidence.text.contains("Built reusable React")));
    }

    #[test]
    fn full_cv_skills_keep_unmatched_items_and_groups() {
        let output = compose_with(&report(), &["cv"]);
        let cv = &output.documents[0].content;
        let frontend = cv
            .lines()
            .find(|line| line.contains("**Frontend**"))
            .unwrap();
        assert!(frontend.contains("React"));
        assert!(frontend.contains("TypeScript"));
        assert!(frontend.contains("Next.js"));
        let quality = cv
            .lines()
            .find(|line| line.contains("**Quality**"))
            .unwrap();
        assert!(quality.contains("Unit tests"));
        assert!(quality.contains("TDD"));
        assert!(quality.contains("ESLint"));
        assert!(cv.contains("**DevOps**"));
    }

    #[test]
    fn education_and_languages_stay_verbatim_and_count_as_coverage() {
        let report = json!({"criteria": [
            {"title": "Computer Science", "weight": 50, "status": "meets"},
            {"title": "English C2", "weight": 50, "status": "meets"}
        ]});
        let output = compose_with(&report, &["cv"]);
        assert!(output.documents[0]
            .content
            .contains("### BSc Computer Science - Example University"));
        assert!(output.documents[0].content.contains("**2016 - 2020**"));
        assert!(output.documents[0].content.contains("- **English**: C2"));
        for requirement in &output.coverage.requirements {
            assert!(!requirement.evidence.is_empty(), "{}", requirement.title);
            assert!(requirement
                .evidence
                .iter()
                .all(|evidence| CV.contains(&evidence.text)));
        }
    }

    #[test]
    fn plain_text_skill_lists_keep_unmatched_items() {
        let primary =
            "Alex Example\n\nSkills\nRust, Kubernetes\n\nExperience\n- Built Rust services.\n";
        let output = compose_english(
            &Request {
                posting: "Requirements:\nRust",
                report: None,
                kinds: &["cv".into()],
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.txt",
            primary,
        )
        .unwrap();
        assert!(output.documents[0].content.contains("Rust"));
        assert!(output.documents[0].content.contains("Rust, Kubernetes"));
    }

    #[test]
    fn cover_letter_uses_templates_and_selected_evidence() {
        let output = compose_with(&report(), &["cover_letter"]);
        let letter = &output.documents[0].content;
        assert!(letter.starts_with(
            "Alex Example\n\n21 November 2026\n\nAcme\n\n**Application for Frontend Developer**\n\nDear Hiring Manager,"
        ), "{letter}");
        assert!(letter.contains("I am applying for the Frontend Developer position at Acme."));
        assert!(letter.contains("built reusable React and TypeScript components"));
        assert!(letter.contains("Thank you for considering my application."));
        assert!(letter.ends_with("Yours faithfully\n\nAlex Example\n\nEnclosure: CV\n"));
        assert!(!letter.contains("Kubernetes"));
        assert!(!letter.contains("Experience building React applications"));
        let evidence = output.letter.unwrap().lines;
        assert_eq!(evidence.len(), 3);
        assert!(
            evidence.iter().all(|line| CV.contains(&line.text)),
            "evidence wording is verbatim"
        );
    }

    #[test]
    fn a_neutral_letter_keeps_the_historical_explanation_shape() {
        let output = compose_with_posting(&report(), &["cover_letter"], "");
        assert!(!output.documents[0].content.contains("Your focus on"));
        let letter = output.letter.unwrap();
        assert_eq!(letter.form, "neutral");
        assert_eq!(letter.dropped, 0);
        assert!(letter.technologies.is_empty());
        assert_eq!(
            letter
                .lines
                .iter()
                .map(|line| (
                    line.matched,
                    line.job.as_deref(),
                    line.requirement.as_deref()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    MatchedKind::Requirement,
                    Some("Frontend Developer - Acme"),
                    Some("Experience building React applications with TypeScript")
                ),
                (
                    MatchedKind::Requirement,
                    Some("Frontend Developer - Acme"),
                    Some(API_AND_TESTING)
                ),
                (
                    MatchedKind::Requirement,
                    Some("Frontend Developer - Acme"),
                    Some(API_AND_TESTING)
                ),
            ]
        );
        // The CV alone carries no letter evidence.
        assert!(compose_with(&report(), &["cv"]).letter.is_none());
        // A phrase without a company name changes nothing either.
        let (content, letter) = letter_for(
            CV,
            &report(),
            None,
            Some("Frontend Developer"),
            Some("builds React tools"),
        );
        assert_eq!(letter.form, "neutral");
        assert!(content.contains("I am applying for the Frontend Developer position."));
        assert!(!content.contains("builds React tools"));
    }

    fn letter_for(
        cv: &str,
        report: &Value,
        company: Option<&str>,
        role: Option<&str>,
        focus: Option<&str>,
    ) -> (String, LetterEvidence) {
        letter_from(cv, report, "", company, role, focus)
    }

    fn letter_from(
        cv: &str,
        report: &Value,
        posting: &str,
        company: Option<&str>,
        role: Option<&str>,
        focus: Option<&str>,
    ) -> (String, LetterEvidence) {
        let kinds = vec!["cover_letter".to_owned()];
        let output = compose_english(
            &Request {
                posting,
                report: Some(report),
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company,
                role,
                focus,
                source: None,
                source_url: None,
            },
            "cv.md",
            cv,
        )
        .unwrap();
        let content = output.documents[0].content.clone();
        (content, output.letter.unwrap())
    }

    /// Compose a cover letter in either language for `cv` against `report`,
    /// returning the full output so tests can also inspect coverage. The
    /// German fixtures use their own letter date and CV path.
    fn letter_output_for(
        cv: &str,
        report: &Value,
        posting: &str,
        role: Option<&str>,
        language: DocumentLanguage,
    ) -> Output {
        let kinds = vec!["cover_letter".to_owned()];
        let (letter_date, path) = match language {
            DocumentLanguage::English => (LETTER_TEST_DATE, "cv.md"),
            DocumentLanguage::German => (NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(), "cv-de.md"),
        };
        compose(
            &Request {
                posting,
                report: Some(report),
                kinds: &kinds,
                short_form: false,
                letter_date,
                requested_language: None,
                company: None,
                role,
                focus: None,
                source: None,
                source_url: None,
            },
            language,
            &resolved_cv(path, cv),
            PreparedInput::NotConfigured,
        )
        .unwrap()
    }

    #[test]
    fn oversized_prepared_motivation_preserves_availability_and_evidence() {
        let cv = "# Alex Example\n\n## Profile\n\nProfile fallback.\n\n## Experience\n\n### Developer - Acme\n\n- Built Rust tools.";
        let input = format!("## Motivation\nlang: en | slot: motivation\n\n{}\n\n## Availability\nlang: en | slot: closing\n\nAvailable in June.", "Excess wording. ".repeat(210).trim());
        let request = Request {
            posting: "Requirements:\n- Rust",
            report: None,
            kinds: &["cover_letter".into()],
            short_form: false,
            letter_date: LETTER_TEST_DATE,
            requested_language: None,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        };
        let output = compose(
            &request,
            DocumentLanguage::English,
            &resolved_cv("cv.md", cv),
            PreparedInput::Captured(input.as_bytes()),
        )
        .unwrap();
        let content = &output.documents[0].content;
        assert!(content.contains("Profile fallback."));
        assert!(content.contains("Available in June."));
        assert!(content.contains("built Rust tools."));
        assert!(!content.contains("Excess wording."));
    }

    #[test]
    fn prepared_topics_ignore_title_and_headings_in_both_origins() {
        let cv = "# Alex Example\n\n## Experience\n\n### Developer - Acme\n\n- Built Rust tools.";
        let report = json!({"criteria": [{"title": "Rust", "weight": 3, "status": "meets"}]});
        let input = "## Title only\nlang: en | slot: motivation | topics: frontend\n\nDo not use title wording.\n\n\
                     ## Heading only\nlang: en | slot: motivation | topics: internship\n\nDo not use heading wording.\n\n\
                     ## Fallback\nlang: en | slot: motivation\n\nUse the untagged paragraph.";
        for report in [None, Some(&report)] {
            let request = Request {
                posting: "Frontend Developer at Acme\n\n## Internship\nGeneral information.\n\nRequirements:\n- Rust",
                report,
                kinds: &["cover_letter".into()],
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            };
            let output = compose(
                &request,
                DocumentLanguage::English,
                &resolved_cv("cv.md", cv),
                PreparedInput::Captured(input.as_bytes()),
            )
            .unwrap();
            assert!(output.documents[0]
                .content
                .contains("Use the untagged paragraph."));
        }
    }

    #[test]
    fn english_prepared_paragraphs_match_saved_criteria_without_counting_company_or_status() {
        let cv = "# Alex Example\n\n## Profile\n\nSystems developer.\n\n## Skills\n\n- Rust\n";
        let report = serde_json::json!({"criteria": [
            {"title": "Rust", "weight": 3, "status": "meets"},
            {"title": "Frontend with Remote", "weight": 0, "status": "misses"}
        ]});
        let input = "## Company-only\nlang: en | slot: motivation | topics: remote\n\nDo not use this.\n\n\
                     ## Saved criterion\nlang: en | slot: motivation | topics: frontend\n\nUse this  unchanged.\n\n\
                     ## Oversized\nlang: en | slot: closing\n\n";
        let input = format!("{input}{}", "Oversized words. ".repeat(250));
        let request = Request {
            posting: "Developer at Remote\nRequirements:\nRust",
            report: Some(&report),
            kinds: &["cover_letter".into()],
            short_form: false,
            letter_date: LETTER_TEST_DATE,
            requested_language: None,
            company: Some("Remote"),
            role: Some("Developer"),
            focus: None,
            source: None,
            source_url: None,
        };
        let output = compose(
            &request,
            DocumentLanguage::English,
            &resolved_cv("cv.md", cv),
            PreparedInput::Captured(input.as_bytes()),
        )
        .unwrap();
        let letter = &output.documents[0].content;
        assert!(letter.contains("\n\nUse this  unchanged.\n\n"));
        assert!(!letter.contains("Do not use this."));
        assert!(!letter.contains("Oversized words."));
        assert!(!letter.contains("Systems developer."));
        let sources = output.letter.unwrap().prepared_paragraphs;
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].title, "Saved criterion");
    }

    #[test]
    fn german_letter_keeps_sourced_wording_and_only_uses_grounded_descriptions() {
        let cv = "# Nora Linden\n\n## Berufserfahrung\n\n\
            ### Entwicklerin – Cedar Works\n03/2025 – heute\n\n\
            - Entwickelte Werkzeuge mit Rust.\n- Prüfte Rust-Dienste.\n\n\
            ## Ausbildung\n\nBachelor in Informatik, Pine College, abgeschlossen 2024.\n\
            Master in Informatik, Oak University, laufend.\n";
        let report = json!({"criteria": [
            {"title": "Rust", "weight": 20, "status": "meets"}
        ]});
        let request = Request {
            posting: "Anforderungen:\nRust",
            report: Some(&report),
            kinds: &["cover_letter".to_owned()],
            short_form: false,
            letter_date: NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(),
            requested_language: None,
            company: Some("Acme"),
            role: Some("Entwicklerin"),
            focus: Some("entwickelt Werkzeuge für die Logistik und für den Handel"),
            source: Some("user"),
            source_url: None,
        };
        let generate = |request: &Request<'_>| {
            compose(
                request,
                DocumentLanguage::German,
                &resolved_cv("cv-de.md", cv),
                PreparedInput::NotConfigured,
            )
            .unwrap()
        };
        let output = generate(&request);
        let letter = &output.documents[0].content;
        assert!(letter.starts_with(concat!(
            "Nora Linden\n\n03.02.2026\n\nAcme\n\n**Bewerbung als Entwicklerin**\n\n",
            "Sehr geehrte Damen und Herren,\n\nich bewerbe mich bei Acme als Entwicklerin.",
        )));
        assert!(letter.contains("Acme entwickelt Werkzeuge für die Logistik und für den Handel."));
        assert!(letter.contains("Meine aktuelle Tätigkeit: Entwicklerin (Cedar Works)."));
        assert!(!letter.contains("Zuletzt war ich"), "{letter}");
        assert!(letter.contains("Bachelor in Informatik (Pine College)."));
        assert!(!letter.contains("Oak University"));
        assert!(letter.contains(
            "Cedar Works · 03/2025 – heute): Entwickelte Werkzeuge mit Rust; Prüfte Rust-Dienste."
        ));
        assert!(letter.ends_with("Mit freundlichen Grüßen\n\nNora Linden\n\nAnlagen\n"));
        assert!(letter.split_whitespace().count() < 250);
        assert_eq!(output.letter.unwrap().lines[1].text, "Prüfte Rust-Dienste.");
        for focus in [
            "builds tools for the logistics and retail industries",
            "Digital Tools",
            "wir entwickeln Werkzeuge für die Logistik und für den Handel",
        ] {
            let output = generate(&Request {
                focus: Some(focus),
                ..request
            });
            assert!(!output.documents[0].content.contains(focus));
            assert_eq!(output.letter.unwrap().form, "neutral");
        }
    }

    #[test]
    fn german_letter_trims_profile_trailing_whitespace_and_separates_motivation_as_paragraph() {
        let cv = concat!(
            "# Nora Linden\n\n## Profil\n\n",
            "Systementwicklerin.  \n",
            "  \n",
            "Ich löse kleine Probleme gern sorgfältig.   \n\n",
            "## Berufserfahrung\n\n### Entwicklerin – Cedar Works\n03/2025 – heute\n\n",
            "- Entwickelte Werkzeuge mit Rust.\n",
        );
        let report = json!({"criteria": [
            {"title": "Rust", "weight": 20, "status": "meets"}
        ]});
        let output = compose(
            &Request {
                posting: "Anforderungen:\nRust",
                report: Some(&report),
                kinds: &["cover_letter".to_owned()],
                short_form: false,
                letter_date: NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(),
                requested_language: None,
                company: Some("Acme"),
                role: Some("Entwicklerin"),
                focus: None,
                source: None,
                source_url: None,
            },
            DocumentLanguage::German,
            &resolved_cv("cv-de.md", cv),
            PreparedInput::NotConfigured,
        )
        .unwrap();
        let content = &output.documents[0].content;
        assert!(
            content.contains(concat!(
                "Systementwicklerin.\n\n",
                "Ich löse kleine Probleme gern sorgfältig.\n\n",
                "Diese Erfahrung möchte ich gern bei Acme einbringen."
            )),
            "{content}"
        );
        assert_no_line_ends_with_whitespace(content);
    }

    #[test]
    fn english_letter_only_states_explicitly_associated_job_and_degree_facts() {
        let cv = "# Alex Example\n\n## Experience\n\n\
            ### Developer - Cedar Works\n**03/2025 – present**\n\n- Built Rust tools.\n\
            ### Engineer - Elm Labs\n2022 - 2024\n\n- Maintained PostgreSQL services.\n\n\
            ## Education\n\nBSc in Computing, Pine College, completed in 2021.\n\
            MSc in Software Engineering, Fir University, completed in 2023.\n\
            PhD in Computer Science, Oak University, in progress.\n";
        let report = json!({"criteria": [
            {"title": "Rust tools", "weight": 10, "status": "meets"},
            {"title": "PostgreSQL services", "weight": 20, "status": "meets"}
        ]});
        let (content, evidence) = letter_for(cv, &report, None, None, None);
        assert!(content.contains("I currently work as a Developer at Cedar Works."));
        assert!(!content.contains("Most recently"), "{content}");
        assert!(content.contains("I completed an MSc in Software Engineering at Fir University."));
        assert!(content.contains(
            "As an Engineer at Elm Labs (2022 - 2024), I maintained PostgreSQL services."
        ));
        assert!(content
            .contains("As a Developer at Cedar Works (03/2025 – present), I built Rust tools."));
        assert_eq!(
            evidence.lines[0].requirement.as_deref(),
            Some("PostgreSQL services")
        );
        assert!(!content.contains("Oak University"));

        let ambiguous = cv.replace("2022 - 2024", "2024 - current").replace(
            "PhD in Computer Science, Oak University, in progress.",
            "MSc in Computing, Oak University, completed in 2024.",
        );
        let (content, _) = letter_for(&ambiguous, &report, None, None, None);
        assert!(!content.contains("currently work"));
        assert!(!content.contains("Most recently"), "{content}");
        assert!(!content.contains("I completed"));

        let undated = cv
            .replace("**03/2025 – present**", "")
            .replace("completed in 2023", "2023");
        let (content, _) = letter_for(&undated, &report, None, None, None);
        assert!(!content.contains("currently work"));
        assert!(!content.contains("Most recently"), "{content}");
        assert!(!content.contains("As a Developer"));
        // Only proven degrees compete: the undated MSc does not suppress
        // the explicitly completed BSc, and neither the MSc nor the
        // in-progress PhD is stated.
        assert!(
            content.contains("I completed a BSc in Computing at Pine College."),
            "{content}"
        );
        assert!(!content.contains("Fir University"), "{content}");
        assert!(!content.contains("Oak University"), "{content}");
    }

    #[test]
    fn english_letter_states_most_recent_role_when_no_job_is_current() {
        use letter::TemplateId;
        let cv = "# Alex Example\n\n## Experience\n\n\
            ### Senior Developer – Cedar Works\n\
            March 2025 – June 2026\n\n\
            - Built Rust tools.\n\n\
            ### Developer – Elm Labs\n\
            2022 - 2024\n\n\
            - Maintained services.\n";
        let report =
            json!({"criteria": [{"title": "Rust tools", "weight": 10, "status": "meets"}]});
        let kinds = vec!["cover_letter".to_owned()];
        let output = compose_english(
            &Request {
                posting: "Requirements:\nRust tools",
                report: Some(&report),
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            cv,
        )
        .unwrap();
        let content = &output.documents[0].content;
        assert!(
            content.contains("Most recently, I worked as a Senior Developer at Cedar Works."),
            "{content}"
        );
        assert!(!content.contains("currently work"), "{content}");
        let parts = output.letter_parts.unwrap();
        let support = parts
            .opening
            .iter()
            .find(|template| matches!(template.id, TemplateId::MostRecentJob))
            .and_then(|template| template.support.as_deref());
        assert_eq!(support, Some("March 2025 – June 2026"));
    }

    #[test]
    fn german_letter_states_most_recent_role_when_no_job_is_current() {
        let cv = "# Alex Example\n\n## Berufserfahrung\n\n\
            ### Frontend-Entwicklerin – Cedar Works\n\
            März 2025 – Juni 2026\n\n\
            - Entwickelte Rust-Werkzeuge.\n\n\
            ### Werkstudentin – Elm Labs\n\
            Januar 2024 – Februar 2025\n\n\
            - Dokumentierte Rust-Werkzeuge.\n";
        let report = json!({"criteria": [
            {"title": "Rust", "weight": 20, "status": "meets"}
        ]});
        let kinds = vec!["cover_letter".to_owned()];
        let request = Request {
            posting: "Anforderungen:\nRust",
            report: Some(&report),
            kinds: &kinds,
            short_form: false,
            letter_date: NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(),
            requested_language: None,
            company: Some("Acme"),
            role: Some("Entwicklerin"),
            focus: None,
            source: None,
            source_url: None,
        };
        let output = compose(
            &request,
            DocumentLanguage::German,
            &resolved_cv("cv-de.md", cv),
            PreparedInput::NotConfigured,
        )
        .unwrap();
        let content = &output.documents[0].content;
        assert!(
            content.contains("Zuletzt war ich als Frontend-Entwicklerin bei Cedar Works tätig."),
            "{content}"
        );
        assert!(!content.contains("Meine aktuelle Tätigkeit"), "{content}");
    }

    #[test]
    fn english_letter_records_technology_mentions_and_a_topic_concept() {
        use letter::Slot;
        let cv = "# Alex Example\n\n## Experience\n\n\
            - Maintained Postgres databases for the team.\n- Used AWS for backups.\n";
        let posting = "About us:\nWe use AWS.\n\nRequirements:\n- Maintain PostgreSQL databases.";
        let output = compose_english(
            &Request {
                posting,
                report: None,
                kinds: &["cover_letter".into()],
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            cv,
        )
        .unwrap();
        let parts = output.letter_parts.unwrap();
        let matched = parts
            .opening
            .iter()
            .flat_map(|sentence| &sentence.slots)
            .find_map(|slot| match slot {
                Slot::Technologies(matches) => Some(matches),
                _ => None,
            })
            .unwrap();
        let [technology] = matched.as_slice() else {
            panic!("expected only PostgreSQL");
        };
        assert_eq!(technology.name, "PostgreSQL");
        assert_eq!(
            technology.posting_requirement,
            "Maintain PostgreSQL databases."
        );
        assert_eq!(
            &technology.posting_requirement[technology.posting_span.clone()],
            "PostgreSQL"
        );
        assert_eq!(&cv[technology.cv_span.clone()], "Postgres");
        assert_eq!(output.letter.unwrap().technologies, ["PostgreSQL"]);

        let anchor = &parts.evidence[0].lines[0];
        assert_eq!(
            anchor.requirement.as_deref(),
            Some("Maintain PostgreSQL databases.")
        );
        assert_eq!(anchor.text, "Maintained Postgres databases for the team.");
        assert!(matches!(
            parts.evidence[0].topic.as_ref().unwrap().slots.as_slice(),
            [Slot::Concept {
                key: "maintain",
                label: "maintenance"
            }]
        ));
    }

    #[test]
    fn english_letter_rejects_reversed_job_periods_without_rewording_evidence() {
        let report =
            json!({"criteria": [{"title": "Rust tools", "weight": 10, "status": "meets"}]});
        for period in ["2024 – 2022", "11/2024 – 2024-02"] {
            let cv = format!(
                "# Alex Example\n\n## Experience\n\n### Engineer - Elm Labs\n\
                 {period}\nCurrent\n\n- Maintained Rust tools for a team.\n"
            );
            let (content, _) = letter_for(&cv, &report, None, None, None);
            assert!(!content.contains("I currently work as"), "{content}");
            assert!(!content.contains("Most recently"), "{content}");
            assert!(!content.contains("As an Engineer at Elm Labs"), "{content}");
            assert!(content.contains("I maintained Rust tools for a team."));
        }
        let cv = "# Alex Example\n\n## Experience\n\n### Engineer - Elm Labs\n\
                  11/2024 – 2024\n\n- Maintained Rust tools for a team.\n";
        let (content, _) = letter_for(cv, &report, None, None, None);
        assert!(content.contains("As an Engineer at Elm Labs (11/2024 – 2024), I maintained Rust"));
        // A month start against a year-only end in the same year cannot be
        // ordered, so no most-recent claim is made from it.
        assert!(!content.contains("Most recently"), "{content}");
    }

    #[test]
    fn english_letter_preserves_leading_acronyms_in_evidence() {
        let cv = "# Alex Example\n\n## Experience\n\n\
            ### Engineer - Elm Labs\n2022 - 2024\n\n\
            - AWS infrastructure was my focus for the team.\n";
        let report =
            json!({"criteria": [{"title": "AWS infrastructure", "weight": 10, "status": "meets"}]});
        let (content, evidence) = letter_for(cv, &report, None, None, None);
        assert!(content.contains("AWS infrastructure was my focus for the team."));
        assert!(!content.contains("I AWS"));
        assert!(!content.contains("aWS"));
        assert_eq!(
            evidence.lines[0].text,
            "AWS infrastructure was my focus for the team."
        );
    }

    const REVIEW_CV: &str =
        "# Mira Lake\n\n## Profile\n\nSoftware engineer with a focus on tools.\n\n\
        ## Experience\n\n### Engineer - Kite Mill\n2024 - present\n\n\
        - Utilizing Rust for internal reports.\n- I maintain Rust libraries.\n\n\
        ### Intern - Fir Works\n2022 - 2023\n\n- Building Rust dashboards.\n\n\
        ## Education\n\nMSc in Computing, Birch College, completed in 2024.\n\
        BSc in Design, Lake College, completed in 2022.\n\
        PhD in Computing, Spring College, in progress.\n";

    fn with_preferences(
        cv: &str,
        language: DocumentLanguage,
        rules: &[&str],
        prepared: PreparedInput<&[u8]>,
    ) -> Output {
        let german = language == DocumentLanguage::German;
        compose_with_preferences(
            &Request {
                posting: if german {
                    "Anforderungen:\n- Rust"
                } else {
                    "Requirements:\n- Rust"
                },
                report: None,
                kinds: &["cv".into(), "cover_letter".into()],
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: Some("Pine Studio"),
                role: None,
                focus: Some(if german {
                    "entwickelt Software für den Handel"
                } else {
                    "builds retail tools"
                }),
                source: Some("user"),
                source_url: None,
            },
            language,
            &resolved_cv("cv.md", cv),
            prepared,
            &rules
                .iter()
                .map(|rule| (*rule).to_owned())
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    #[test]
    fn english_predicates_follow_their_own_jobs_and_keep_original_evidence() {
        let output = with_preferences(
            REVIEW_CV,
            DocumentLanguage::English,
            &[],
            PreparedInput::NotConfigured,
        );
        let letter = &output.documents[1].content;
        assert!(letter.contains("I utilize Rust for internal reports. I maintain Rust libraries. I built Rust dashboards."), "{letter}");
        let evidence = output.letter.unwrap();
        assert_eq!(evidence.lines.len(), 3);
        for line in &evidence.lines {
            assert!(REVIEW_CV.contains(&line.text));
            assert!(output.documents[0].content.contains(&line.text));
        }
        let report = json!({"criteria": [{"title":"Kubernetes", "status":"meets"}]});
        let (fallback, sources) = letter_for(REVIEW_CV, &report, None, Some("Engineer"), None);
        assert!(fallback.contains("As an Engineer at Kite Mill, I utilize Rust for internal reports and maintain Rust libraries."), "{fallback}");
        assert!(sources
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Fallback));
    }

    #[test]
    fn preferences_change_only_the_letter_and_record_only_effective_rules() {
        let generate = |rules: &[&str]| {
            with_preferences(
                REVIEW_CV,
                DocumentLanguage::English,
                rules,
                PreparedInput::NotConfigured,
            )
        };
        let original = generate(&[]);
        let rules = [
            OMIT_COMPANY_DESCRIPTION,
            COMBINE_EDUCATION,
            OMIT_TECHNOLOGY_MATCH,
            OMIT_ENCLOSURE,
            FIRST_PERSON_PROFILE,
            EXPAND_MOTIVATION,
        ];
        let output = generate(&rules);
        assert_eq!(original.documents[0].content, output.documents[0].content);
        assert_eq!(original.coverage, output.coverage);
        let letter = &output.documents[1].content;
        assert!(letter.contains("I am a software engineer with a focus on tools."));
        assert!(letter.contains(
            "I completed an MSc in Computing at Birch College and a BSc in Design at Lake College."
        ));
        assert!(letter.contains("What appeals to me about the role"));
        for omitted in [
            "builds retail tools",
            "Enclosure:",
            "Your focus on",
            "Spring College",
        ] {
            assert!(!letter.contains(omitted), "{letter}");
        }
        let evidence = output.letter.unwrap();
        assert_eq!(evidence.form, "neutral");
        assert_eq!(evidence.applied_rules, rules);
        assert!(evidence.technologies.is_empty());
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["appliedRules"], json!(rules));
        assert_eq!(prompt["technologies"], json!([]));
        let omitted = generate(&[
            COMBINE_EDUCATION,
            OMIT_EDUCATION,
            FIRST_PERSON_PROFILE,
            OMIT_PROFILE,
            OMIT_PROFILE,
            "unrecognized",
        ]);
        assert_eq!(
            omitted.letter.unwrap().applied_rules,
            [OMIT_EDUCATION, OMIT_PROFILE]
        );
        assert!(!omitted.documents[1].content.contains("College"));
        assert!(!omitted.documents[1].content.contains("focus on tools"));
        assert_eq!(
            original.documents[1].content,
            generate(&[]).documents[1].content
        );
    }

    #[test]
    fn preferences_do_not_rewrite_prepared_paragraphs_or_infer_an_extra_degree() {
        let cv = REVIEW_CV.replace(
            "BSc in Design, Lake College, completed in 2022.",
            "### BSc in Design - Lake College\n2019 - 2022",
        );
        let prose = "Utilizing Rust is one reason I applied.  I enjoy the work.";
        let prepared = format!("## Tools\nlang: en | slot: motivation\n\n{prose}");
        let output = with_preferences(
            &cv,
            DocumentLanguage::English,
            &[FIRST_PERSON_PROFILE, EXPAND_MOTIVATION, COMBINE_EDUCATION],
            PreparedInput::Captured(prepared.as_bytes()),
        );
        let letter = &output.documents[1].content;
        assert!(letter.contains(&format!("\n\n{prose}\n\n")));
        assert!(!letter.contains("Lake College"));
        assert!(!letter.contains("Spring College"));
        assert!(output.letter.unwrap().applied_rules.is_empty());
    }

    #[test]
    fn german_preferences_use_german_templates() {
        let cv = "# Mira Lake\n\n## Profil\n\nSoftwareentwicklerin mit Erfahrung im Handel.\n\n\
            ## Berufserfahrung\n\n### Entwicklerin – Kite Mill\n04/2024 – heute\n\n\
            - Entwickelte Werkzeuge mit Rust.\n\n## Ausbildung\n\n\
            Master in Informatik, Birch College, abgeschlossen 2024.\n\
            Bachelor in Design, Lake College, abgeschlossen 2022.\n";
        let output = with_preferences(
            cv,
            DocumentLanguage::German,
            &[
                COMBINE_EDUCATION,
                FIRST_PERSON_PROFILE,
                EXPAND_MOTIVATION,
                OMIT_ENCLOSURE,
            ],
            PreparedInput::NotConfigured,
        );
        let letter = &output.documents[1].content;
        assert!(
            letter.contains("Ich bin Softwareentwicklerin mit Erfahrung im Handel."),
            "{letter}"
        );
        assert!(letter.contains("Meine Studienabschlüsse sind Master in Informatik (Birch College) und Bachelor in Design (Lake College)."));
        assert!(letter.contains("Mich reizt an der Stelle"));
        assert!(letter.ends_with("Mit freundlichen Grüßen\n\nMira Lake\n"));
        assert!(letter.contains("Entwickelte Werkzeuge mit Rust."));
    }

    #[test]
    fn a_short_english_letter_uses_profile_not_extra_or_repeated_evidence() {
        let cv = "# Alex Example\n\n## Profile\n\nSystems developer.\n\nI enjoy solving small problems carefully.\n\n\
            ## Experience\n\n### Developer - Cedar Works\n2023 - present\n\n\
            - Built Rust tools for accounting.\n- Trained colleagues in procurement.\n\n\
            ### Developer - Fir Labs\n2020 - 2022\n\n\
            - Built Rust tools for accounting.\n- Built Rust tools for inventory.\n";
        let report = json!({"criteria": [
            {"title": "Rust tools", "weight": 30, "status": "meets"},
            {"title": "Accounting tools", "weight": 10, "status": "misses"}
        ]});
        let (content, evidence) = letter_for(cv, &report, Some("Elm Labs"), None, None);
        assert_eq!(evidence.lines.len(), 2);
        assert!(content
            .contains("I built Rust tools for accounting and built Rust tools for inventory."));
        assert!(
            !content.contains("As a Developer"),
            "mixed jobs have no lead-in"
        );
        assert!(!content.contains("procurement"));
        assert_eq!(
            content.matches("built Rust tools for accounting").count(),
            1
        );
        assert!(content.contains("Systems developer.\n\nI enjoy solving small problems carefully."));
        assert!(content.contains("I would like to bring this experience to Elm Labs."));
        assert!(content.split_whitespace().count() < 250);
    }

    #[test]
    fn english_letter_trims_profile_trailing_whitespace_and_separates_motivation_as_paragraph() {
        let cv = concat!(
            "# Nora Linden\n\n## Profile\n\n",
            "Systems developer.  \n",
            "  \n",
            "I enjoy solving small problems carefully.   \n\n",
            "## Experience\n\n### Developer - Cedar Works\n2023 - present\n\n",
            "- Built Rust tools for accounting.\n",
        );
        let report = json!({"criteria": [
            {"title": "Rust tools", "weight": 30, "status": "meets"}
        ]});
        let (content, _) = letter_for(cv, &report, Some("Elm Labs"), None, None);
        assert!(
            content.contains(concat!(
                "Systems developer.\n\n",
                "I enjoy solving small problems carefully.\n\n",
                "I would like to bring this experience to Elm Labs."
            )),
            "{content}"
        );
        assert_no_line_ends_with_whitespace(&content);
    }

    #[test]
    fn english_opening_can_use_explicit_current_role_and_markdown_degree_entries() {
        let cv = "# Alex Example\n\n## Work Experience\n\n\
            ### Developer at Cedar Works\nCurrent\n\n- Built Rust tools.\n\n\
            ## Academic Background\n\n### BSc Computing - Pine College\n**Completed in 2020**\n\n\
            ### MSc Software Engineering - Fir University\n**In progress**\n";
        let report =
            json!({"criteria": [{"title": "Rust tools", "weight": 10, "status": "meets"}]});
        let (content, _) = letter_for(cv, &report, None, None, None);
        assert!(content.contains("I currently work as a Developer at Cedar Works."));
        assert!(
            !content.contains("As a Developer at Cedar Works"),
            "no explicit period for a lead-in"
        );
        assert!(content.contains("I completed a BSc Computing at Pine College."));
        assert!(!content.contains("Fir University"));
    }

    #[test]
    fn english_letter_infers_completed_degree_from_past_education_period() {
        let cv = "# Nora Linden\n\n## Education\n\n\
            ### Bachelor of Science in Economics - Pine University\n\
            Sept. 2014 - Apr. 2020\n";
        let report =
            json!({"criteria": [{"title": "Rust tools", "weight": 10, "status": "meets"}]});
        let (content, _) = letter_for(cv, &report, None, None, None);
        assert!(
            content.contains("I completed a Bachelor of Science in Economics at Pine University."),
            "{content}"
        );
        let future = cv.replace("Sept. 2014 - Apr. 2020", "Sept. 2024 - Apr. 2028");
        let (content, _) = letter_for(&future, &report, None, None, None);
        assert!(!content.contains("I completed a Bachelor"), "{content}");
    }

    #[test]
    fn german_letter_infers_completed_degree_from_past_education_period() {
        let cv = "# Nora Linden\n\n## Ausbildung\n\n\
            ### Bachelor in Informatik – Pine College\n\
            Sept. 2014 – Apr. 2020\n";
        let report = json!({"criteria": [
            {"title": "Rust", "weight": 20, "status": "meets"}
        ]});
        let kinds = vec!["cover_letter".to_owned()];
        let generate = |cv: &str| {
            compose(
                &Request {
                    posting: "Anforderungen:\nRust",
                    report: Some(&report),
                    kinds: &kinds,
                    short_form: false,
                    letter_date: NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(),
                    requested_language: None,
                    company: None,
                    role: None,
                    focus: None,
                    source: None,
                    source_url: None,
                },
                DocumentLanguage::German,
                &resolved_cv("cv-de.md", cv),
                PreparedInput::NotConfigured,
            )
            .unwrap()
        };
        let output = generate(cv);
        let content = &output.documents[0].content;
        assert!(
            content
                .contains("Mein höchster Studienabschluss: Bachelor in Informatik (Pine College)."),
            "{content}"
        );
        let future = cv.replace("Sept. 2014 – Apr. 2020", "Sept. 2024 – Apr. 2028");
        let output = generate(&future);
        assert!(
            !output.documents[0]
                .content
                .contains("Mein höchster Studienabschluss"),
            "{}",
            output.documents[0].content
        );
    }

    #[test]
    fn direct_english_letter_can_use_a_posting_with_only_duties() {
        let output = compose_english(
            &Request {
                posting: "Responsibilities:\nBuild reusable React components for portals.",
                report: None,
                kinds: &["cover_letter".into()],
                short_form: false,
                letter_date: NaiveDate::from_ymd_opt(2026, 11, 5).unwrap(),
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            CV,
        )
        .unwrap();
        let letter = &output.documents[0].content;
        assert!(letter.starts_with("Alex Example\n\n5 November 2026\n\n**Application for"));
        assert!(letter.contains("built reusable React and TypeScript components"));
    }

    #[test]
    fn company_phrase_with_a_matching_cv_line_quotes_it_once() {
        let (content, letter) = letter_for(
            CV,
            &report(),
            Some("Acme"),
            Some("Frontend Developer"),
            Some("builds React and TypeScript tools for customer portals"),
        );
        assert!(content.contains("I am applying for the Frontend Developer position at Acme. Acme builds React and TypeScript tools for customer portals."));
        assert_eq!(
            content
                .matches("built reusable React and TypeScript components")
                .count(),
            1
        );
        assert!(content.contains("I would like to bring this experience to Acme."));
        assert_eq!(letter.form, "company_match");
        assert_eq!(letter.dropped, 0);
        assert_eq!(
            letter
                .lines
                .iter()
                .map(|line| (
                    line.matched,
                    line.text.as_str(),
                    line.requirement.as_deref()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    MatchedKind::Requirement,
                    "Built reusable React and TypeScript components for a customer portal.",
                    Some("Experience building React applications with TypeScript")
                ),
                (
                    MatchedKind::Requirement,
                    "Integrated REST APIs into backend microservices.",
                    Some(API_AND_TESTING)
                ),
                (
                    MatchedKind::Requirement,
                    "Wrote Playwright end-to-end tests.",
                    Some(API_AND_TESTING)
                ),
            ],
            "the company description leaves requirement selection intact"
        );
        assert_eq!(
            letter.lines[0].job.as_deref(),
            Some("Frontend Developer - Acme")
        );
        // A company description must never select otherwise unmatched evidence.
        let (content, letter) = letter_for(
            CV,
            &report(),
            Some("Acme"),
            None,
            Some("turns sales data into decisions"),
        );
        assert!(content.contains("Acme turns sales data into decisions."));
        assert!(!content.contains("analysed sales data"));
        assert_eq!(letter.lines.len(), 3);
    }

    #[test]
    fn company_phrase_without_a_matching_cv_line_keeps_three_requirement_lines() {
        let (content, letter) = letter_for(
            CV,
            &report(),
            Some("Acme"),
            Some("Frontend Developer"),
            Some("makes accounting software for small firms"),
        );
        assert!(content.contains("Acme makes accounting software for small firms."));
        assert_eq!(letter.form, "company");
        assert_eq!(letter.lines.len(), 3);
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Requirement));
        // One shared token is not enough.
        let (_, letter) = letter_for(
            CV,
            &report(),
            Some("Acme"),
            None,
            Some("serves customer teams"),
        );
        assert_eq!(letter.form, "company");
    }

    #[test]
    fn stop_words_never_count_as_shared_vocabulary() {
        let cv = "# Alex Example\n\n## Experience\n\n### Engineer - Initech\n\n- Maintained the company platform services and systems.\n- Built React dashboards.\n";
        let report =
            json!({"criteria": [{"title": "React dashboards", "weight": 10, "status": "meets"}]});
        let (content, letter) = letter_for(
            cv,
            &report,
            Some("Initech"),
            None,
            Some("offers company platform services and systems"),
        );
        assert_eq!(letter.form, "company");
        assert!(!content.contains("maintained the company platform"));
    }

    #[test]
    fn equally_strong_requirement_matches_resolve_by_cv_order() {
        let first = "- Maintained data pipelines for finance.";
        let second = "- Migrated data pipelines to the cloud.";
        let report =
            json!({"criteria": [{"title": "Data pipelines", "weight": 10, "status": "meets"}]});
        for (order, expected) in [([first, second], first), ([second, first], second)] {
            let cv = format!(
                "# Alex Example\n\n## Experience\n\n### Engineer - Initech\n\n{}\n\n## Projects\n\n### Side project\n\n{}\n",
                order[0], order[1]
            );
            let (_, letter) = letter_for(
                &cv,
                &report,
                Some("Contoso"),
                None,
                Some("runs data pipelines for retailers"),
            );
            assert_eq!(letter.form, "company_match");
            assert_eq!(letter.lines[0].text, expected.trim_start_matches("- "));
            assert_eq!(letter.lines[0].job.as_deref(), Some("Engineer - Initech"));
            assert_eq!(letter.lines[1].job.as_deref(), Some("Side project"));
        }
    }

    #[test]
    fn company_letters_are_deterministic() {
        let compose_twice = || {
            letter_for(
                CV,
                &report(),
                Some("Acme"),
                Some("Frontend Developer"),
                Some("builds React and TypeScript tools for customer portals"),
            )
        };
        assert_eq!(compose_twice(), compose_twice());
    }

    #[test]
    fn long_letters_drop_the_lowest_ranked_requirement_lines() {
        let padding = "with careful reviews and clear notes ".repeat(31);
        let bullets = (1..=3)
            .map(|index| format!("- Built React dashboards for team {index} {padding}"))
            .collect::<Vec<_>>()
            .join("\n");
        let cv =
            format!("# Alex Example\n\n## Experience\n\n### Engineer - Initech\n\n{bullets}\n");
        let report =
            json!({"criteria": [{"title": "React dashboards", "weight": 10, "status": "meets"}]});
        for (company, focus, form) in [
            (None, None, "neutral"),
            (Some("Initech"), Some("sells garden furniture"), "company"),
            (
                Some("Initech"),
                Some("builds React dashboards"),
                "company_match",
            ),
        ] {
            let (content, letter) = letter_for(&cv, &report, company, None, focus);
            assert_eq!(letter.form, form);
            assert!(content.split_whitespace().count() <= 400, "{form}");
            assert_eq!(letter.lines.len() + letter.dropped, 3, "{form}");
            assert!(letter.dropped > 0, "{form}");
            for line in &letter.lines {
                assert!(
                    content.contains(&line.text.replacen("Built", "built", 1)),
                    "{form}: CV lines are never shortened"
                );
            }
            assert_eq!(
                letter.lines.last().unwrap().text.trim_end(),
                format!(
                    "Built React dashboards for team {} {padding}",
                    letter.lines.len()
                )
                .trim_end(),
                "{form}: the lowest-ranked lines go first"
            );
        }
        // An oversized line is dropped whole rather than shortened.
        let cv = format!(
            "# Alex Example\n\n## Experience\n\n### Engineer - Initech\n\n- Built React dashboards {}\n",
            padding.repeat(3)
        );
        let (content, letter) = letter_for(&cv, &report, None, None, None);
        assert!(!content.contains("built React dashboards"));
        assert_eq!((letter.lines.len(), letter.dropped), (0, 1));
    }

    #[test]
    fn a_company_name_that_looks_like_a_list_marker_stays_text() {
        assert_eq!(paragraph_start("1. FC Example"), "1\\. FC Example");
        assert_eq!(paragraph_start("2) Studio"), "2\\) Studio");
        assert_eq!(paragraph_start("7."), "7\\.");
        for unchanged in ["Acme", "3M", "1.FC", "1&1", "2023 Labs", "1234567890. Big"] {
            assert_eq!(paragraph_start(unchanged), unchanged);
        }
        let (content, _) = letter_for(
            CV,
            &report(),
            Some("1. FC Example"),
            None,
            Some("makes accounting software"),
        );
        assert!(content.contains("\n\n1\\. FC Example\n\n"));
        assert!(content.contains("1. FC Example makes accounting software."));
        assert!(content.contains("I am applying for a position at 1. FC Example."));
    }

    #[test]
    fn weights_reorder_bullets_only_inside_their_original_job() {
        let report = json!({"criteria": [
            {"title": "React TypeScript", "weight": 10, "status": "meets"},
            {"title": "REST APIs", "weight": 90, "status": "meets"},
            {"title": "SQL", "weight": 0, "status": "meets"}
        ]});
        let output = compose_with(&report, &["cv"]);
        assert_eq!(
            output.coverage.requirements[2].weight, 0,
            "preserve rounded report weights"
        );
        let cv = &output.documents[0].content;
        let experience = cv.split_once("## Experience").unwrap().1;
        assert!(
            experience.find("Integrated REST APIs").unwrap()
                < experience.find("Built reusable React").unwrap()
        );
        assert!(
            experience.find("Frontend Developer - Acme").unwrap()
                < experience.find("Business Analyst - Beta").unwrap()
        );
        let first_job = experience.split_once("### Business Analyst").unwrap().0;
        assert!(!first_job.contains("Analysed sales data"));
    }

    #[test]
    fn unmatched_requirements_add_no_wording_and_empty_bullet_jobs_are_retained() {
        // Secondary career materials never reach composition: the resolver
        // hands over the Primary CV only (see `language::tests`).
        let primary = "# Alex Example\n\n## Experience\n\n### Current role\n2023 - present\n\n### Earlier role\n- Built Rust services.\n\n## Projects\n\n### Unrelated project\n- Designed posters.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let output = compose_english(
            &Request {
                posting: "",
                report: Some(&report),
                kinds: &["cv".into(), "cover_letter".into()],
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "primary.md",
            primary,
        )
        .unwrap();
        let cv = &output.documents[0].content;
        assert!(cv.contains("### Current role"));
        assert!(cv.contains("2023 - present"));
        assert!(cv.contains("### Earlier role"));
        assert!(cv.contains("Unrelated project"));
        assert!(output
            .documents
            .iter()
            .all(|document| !document.content.contains("Operated Kubernetes")));
        assert!(output.coverage.requirements[0].evidence.is_empty());
    }

    #[test]
    fn role_matched_lines_quotes_role_matched_job_when_no_requirement_matches() {
        let cv = "# Nora Linden\n\n## Summary\n\nSystems developer.\n\n## Experience\n\n\
            ### Data Engineer - Elm Labs\n2023 - 2024\n\n\
            - Modelled warehouse pipelines for finance reports.\n\
            - Tuned nightly import jobs for accuracy.\n\n\
            ### Backend Developer - Birch Systems\n2022 - 2023\n\n\
            - Maintained billing services for internal teams.\n\
            - Automated nightly data exports.\n\n\
            ### Frontend Developer - Cedar Works\n2021 - 2022\n\n\
            - Built accessible dashboards for customer teams.\n\
            - Shipped reusable interface components.\n\
            - Reviewed pull requests with designers.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let output = letter_output_for(
            cv,
            &report,
            "Requirements:\nKubernetes",
            Some("Frontend Developer"),
            DocumentLanguage::English,
        );
        let content = &output.documents[0].content;
        assert!(
            content.contains(
                "As a Frontend Developer at Cedar Works, I \
                built accessible dashboards for customer teams and \
                shipped reusable interface components."
            ),
            "{content}"
        );
        assert!(!content.contains("Reviewed pull requests"), "{content}");
        assert!(!content.contains("billing services"), "{content}");
        let letter = output.letter.unwrap();
        assert_eq!(
            letter
                .lines
                .iter()
                .map(|line| (
                    line.matched,
                    line.text.as_str(),
                    line.requirement.as_deref(),
                    line.job.as_deref()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    MatchedKind::Fallback,
                    "Built accessible dashboards for customer teams.",
                    None,
                    Some("Frontend Developer - Cedar Works")
                ),
                (
                    MatchedKind::Fallback,
                    "Shipped reusable interface components.",
                    None,
                    Some("Frontend Developer - Cedar Works")
                ),
            ]
        );
        assert!(output.coverage.requirements[0].evidence.is_empty());

        // With a matching requirement the letter quotes it as before and
        // no fallback paragraph appears.
        let report = json!({"criteria": [
            {"title": "accessible dashboards", "weight": 100, "status": "meets"}
        ]});
        let (content, letter) = letter_for(cv, &report, None, Some("Frontend Developer"), None);
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Requirement));
        assert!(
            !content.contains("As a Frontend Developer at Cedar Works, I"),
            "{content}"
        );
    }

    #[test]
    fn german_role_matched_lines_quotes_role_matched_job_when_no_requirement_matches() {
        let cv = "# Nora Linden\n\n## Berufserfahrung\n\n\
            ### Backend-Entwicklerin – Elm Labs\n2022 - 2024\n\n\
            - Wartete Abrechnungsdienste für interne Teams.\n\
            - Automatisierte nächtliche Datenexporte.\n\n\
            ### Frontend-Entwicklerin – Cedar Works\n2021 - 2022\n\n\
            - Erstellte barrierefreie Dashboards für Kundenteams.\n\
            - Lieferte wiederverwendbare Oberflächenkomponenten.\n\
            - Prüfte Pull Requests mit Designern.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let output = letter_output_for(
            cv,
            &report,
            "Anforderungen:\nKubernetes",
            Some("Frontend-Entwicklerin"),
            DocumentLanguage::German,
        );
        let content = &output.documents[0].content;
        assert!(
            content.contains(
                "Als Frontend-Entwicklerin bei Cedar Works habe ich unter anderem: \
                Erstellte barrierefreie Dashboards für Kundenteams; \
                Lieferte wiederverwendbare Oberflächenkomponenten."
            ),
            "{content}"
        );
        assert!(
            !content.contains("Pull Requests mit Designern"),
            "{content}"
        );
        assert!(!content.contains("Abrechnungsdienste"), "{content}");
        let letter = output.letter.unwrap();
        assert_eq!(
            letter
                .lines
                .iter()
                .map(|line| (
                    line.matched,
                    line.text.as_str(),
                    line.requirement.as_deref()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    MatchedKind::Fallback,
                    "Erstellte barrierefreie Dashboards für Kundenteams.",
                    None
                ),
                (
                    MatchedKind::Fallback,
                    "Lieferte wiederverwendbare Oberflächenkomponenten.",
                    None
                ),
            ]
        );
        assert!(output.coverage.requirements[0].evidence.is_empty());
    }

    #[test]
    fn role_matched_lines_uses_current_entry_when_no_title_matches() {
        // With no title overlap for the posting role, the most recent
        // entry — here the current one, listed first — supplies it.
        let cv = "# Nora Linden\n\n## Experience\n\n\
            ### Frontend Developer - Cedar Works\n2024 - present\n\n\
            - Built accessible dashboards for customer teams.\n\
            - Shipped reusable interface components.\n\
            - Reviewed pull requests with designers.\n\n\
            ### Backend Developer - Elm Labs\n2022 - 2024\n\n\
            - Maintained billing services for internal teams.\n\
            - Automated nightly data exports.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let (content, letter) = letter_for(cv, &report, None, Some("Data Analyst"), None);
        assert!(
            content.contains("As a Frontend Developer at Cedar Works, I built"),
            "{content}"
        );
        assert!(!content.contains("billing services"), "{content}");
        assert_eq!(letter.lines.len(), 2);
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Fallback));
    }

    #[test]
    fn role_matched_lines_uses_latest_period_entry_when_no_title_matches() {
        // Most recent is by period, not CV order: the current entry is
        // listed second here, and the later-ended entry second in the
        // variant without a current job.
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let cv = "# Nora Linden\n\n## Experience\n\n\
            ### Backend Developer - Elm Labs\n2020 - 2022\n\n\
            - Maintained billing services for internal teams.\n\
            - Automated nightly data exports.\n\n\
            ### Frontend Developer - Cedar Works\n2024 - present\n\n\
            - Built accessible dashboards for customer teams.\n\
            - Shipped reusable interface components.\n";
        let (content, letter) = letter_for(cv, &report, None, Some("Data Analyst"), None);
        assert!(
            content.contains("As a Frontend Developer at Cedar Works, I built"),
            "{content}"
        );
        assert!(!content.contains("billing services"), "{content}");
        assert_eq!(letter.lines.len(), 2);
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Fallback));

        let cv = "# Nora Linden\n\n## Experience\n\n\
            ### Backend Developer - Elm Labs\n2020 - 2022\n\n\
            - Maintained billing services for internal teams.\n\
            - Automated nightly data exports.\n\n\
            ### Frontend Developer - Cedar Works\n2023 - 2024\n\n\
            - Built accessible dashboards for customer teams.\n\
            - Shipped reusable interface components.\n";
        let (content, letter) = letter_for(cv, &report, None, Some("Data Analyst"), None);
        assert!(
            content.contains("As a Frontend Developer at Cedar Works, I built"),
            "{content}"
        );
        assert!(!content.contains("billing services"), "{content}");
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Fallback));
    }

    #[test]
    fn role_matched_lines_uses_neutral_lead_when_title_or_company_unavailable() {
        let cv = "# Nora Linden\n\n## Experience\n\n\
            ### Frontend Developer\n2024 - present\n\n\
            - Built accessible dashboards for customer teams.\n\
            - Shipped reusable interface components.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let (content, letter) = letter_for(cv, &report, None, Some("Frontend Developer"), None);
        assert!(
            content.contains("Among other things, I built accessible dashboards for customer teams and shipped reusable interface components."),
            "{content}"
        );
        assert_eq!(letter.lines.len(), 2);
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Fallback));

        let cv = "# Nora Linden\n\n## Berufserfahrung\n\n\
            ### Frontend-Entwicklerin\n2024 - heute\n\n\
            - Erstellte barrierefreie Dashboards für Kundenteams.\n\
            - Lieferte wiederverwendbare Oberflächenkomponenten.\n";
        let output = letter_output_for(
            cv,
            &report,
            "Anforderungen:\nKubernetes",
            Some("Frontend-Entwicklerin"),
            DocumentLanguage::German,
        );
        let content = &output.documents[0].content;
        assert!(
            content.contains("Unter anderem: Erstellte barrierefreie Dashboards für Kundenteams; Lieferte wiederverwendbare Oberflächenkomponenten."),
            "{content}"
        );
        let letter = output.letter.unwrap();
        assert_eq!(letter.lines.len(), 2);
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == MatchedKind::Fallback));
    }

    #[test]
    fn role_matched_lines_quotes_first_two_bullets_even_when_first_duplicates_profile_line() {
        let cv = "# Nora Linden\n\n## Summary\n\n\
            Built accessible dashboards for customer teams.\n\n\
            ## Experience\n\n\
            ### Frontend Developer - Cedar Works\n2021 - 2022\n\n\
            - Built accessible dashboards for customer teams.\n\
            - Shipped reusable interface components.\n\
            - Reviewed pull requests with designers.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let (content, letter) = letter_for(cv, &report, None, Some("Frontend Developer"), None);
        assert_eq!(
            letter
                .lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Built accessible dashboards for customer teams.",
                "Shipped reusable interface components.",
            ],
            "{content}"
        );
        assert!(!content.contains("Reviewed pull requests"), "{content}");
    }

    #[test]
    fn matched_kind_serializes_exactly_as_requirement_or_fallback() {
        assert_eq!(
            serde_json::to_string(&MatchedKind::Requirement).unwrap(),
            "\"requirement\""
        );
        assert_eq!(
            serde_json::to_string(&MatchedKind::Fallback).unwrap(),
            "\"fallback\""
        );
        let line = LetterLine {
            text: "Built accessible dashboards for customer teams.".to_owned(),
            job: Some("Frontend Developer - Cedar Works".to_owned()),
            matched: MatchedKind::Fallback,
            requirement: None,
        };
        let value = serde_json::to_value(&line).unwrap();
        assert_eq!(value["matched"], "fallback");
    }

    #[test]
    fn long_role_matched_letter_drops_whole_lines() {
        let padding = "with careful reviews and clear notes ".repeat(31);
        let bullets = (1..=3)
            .map(|index| format!("- Built dashboards for team {index} {padding}"))
            .collect::<Vec<_>>()
            .join("\n");
        let cv = format!("# Nora Linden\n\n## Experience\n\n### Engineer - Initech\n\n{bullets}\n");
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let (content, letter) = letter_for(&cv, &report, None, None, None);
        assert!(content.split_whitespace().count() <= 400, "{content}");
        assert_eq!((letter.lines.len(), letter.dropped), (1, 1));
        assert_eq!(letter.lines[0].matched, MatchedKind::Fallback);
        assert!(content.contains(&letter.lines[0].text.replacen("Built", "built", 1)));
    }

    #[test]
    fn missing_company_and_role_use_neutral_opening() {
        let kinds = vec!["cover_letter".to_owned()];
        let output = compose_english(
            &Request {
                posting: "",
                report: Some(&report()),
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            CV,
        )
        .unwrap();
        assert!(output.documents[0]
            .content
            .contains("I am applying for the advertised position."));
    }

    #[test]
    fn direct_requirements_use_heading_weights_and_select_cv_lines() {
        let posting = "Requirements:\nReact and TypeScript\nREST APIs\nNice to have:\nKubernetes";
        let kinds = vec!["cv".to_owned()];
        let output = compose_english(
            &Request {
                posting,
                report: None,
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            CV,
        )
        .unwrap();
        let cv = &output.documents[0].content;
        assert!(cv.contains("Built reusable React and TypeScript components"));
        assert!(cv.contains("Integrated REST APIs"));
        assert!(
            !cv.contains("Kubernetes"),
            "missing direct requirement is a gap, not new text"
        );
        let kubernetes = output
            .coverage
            .requirements
            .iter()
            .find(|requirement| requirement.title == "Kubernetes")
            .unwrap();
        assert!(kubernetes.evidence.is_empty());
        let react = output
            .coverage
            .requirements
            .iter()
            .find(|requirement| requirement.title == "React and TypeScript")
            .unwrap();
        assert_eq!(react.weight, 3);
        let kubernetes_weight = output
            .coverage
            .requirements
            .iter()
            .find(|requirement| requirement.title == "Kubernetes")
            .unwrap()
            .weight;
        assert_eq!(kubernetes_weight, 1);
    }

    #[test]
    fn output_is_deterministic() {
        let first = compose_with(&report(), &["cv", "cover_letter"]);
        let second = compose_with(&report(), &["cv", "cover_letter"]);
        assert_eq!(
            first
                .documents
                .iter()
                .map(|document| &document.content)
                .collect::<Vec<_>>(),
            second
                .documents
                .iter()
                .map(|document| &document.content)
                .collect::<Vec<_>>()
        );
        assert_eq!(first.coverage, second.coverage);
        assert_eq!(first.prompt, second.prompt);
    }

    #[test]
    fn prompt_has_local_provenance_and_no_requirement_copy_in_document() {
        let output = compose_with(&report(), &["cv"]);
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["version"], PROMPT_VERSION);
        assert_eq!(prompt["origin"], "evaluation");
        assert_eq!(prompt["primaryCv"], "cv.md");
        assert!(prompt["fingerprint"]
            .as_str()
            .unwrap()
            .starts_with("fnv1a64:"));
        assert_eq!(prompt["criteria"].as_array().unwrap().len(), 3);
        assert!(!output.documents[0].content.contains("Kubernetes"));
    }

    #[test]
    fn prompts_record_the_confirmed_company_details() {
        let kinds = vec!["cover_letter".to_owned()];
        let request = Request {
            posting: "Requirements:\nReact and TypeScript",
            report: None,
            kinds: &kinds,
            short_form: false,
            letter_date: LETTER_TEST_DATE,
            requested_language: None,
            company: Some("Contoso"),
            role: Some("Data Engineer"),
            focus: Some("builds analytics for retailers"),
            source: Some("website"),
            source_url: Some("https://contoso.example/about"),
        };
        let output = compose_english(&request, "cv.md", CV).unwrap();
        assert!(output.documents[0]
            .content
            .contains("I am applying for the Data Engineer position at Contoso."));
        let expected = [
            ("company", "Contoso"),
            ("role", "Data Engineer"),
            ("focus", "builds analytics for retailers"),
            ("source", "website"),
            ("sourceUrl", "https://contoso.example/about"),
        ];
        for prompt in [
            output.prompt,
            failure_prompt(&request, DocumentLanguage::English),
        ] {
            let prompt: Value = serde_json::from_str(&prompt).unwrap();
            for (key, value) in expected {
                assert_eq!(prompt[key], value, "{key}");
            }
        }
        // Without company details the fields are recorded as absent.
        let neutral = compose_with(&report(), &["cv"]);
        let prompt: Value = serde_json::from_str(&neutral.prompt).unwrap();
        assert_eq!(prompt["focus"], Value::Null);
        assert_eq!(prompt["sourceUrl"], Value::Null);
    }

    #[test]
    fn v5_prompts_record_the_language_choice_and_prepared_paragraphs() {
        let cv = "# Alex Example

## Profile

Systems developer.

## Skills

- Rust
";
        let prepared = "## Why Rust
lang: en | slot: motivation

I enjoy Rust.
";
        let kinds = vec!["cv".to_owned(), "cover_letter".to_owned()];
        let request = Request {
            posting: "Requirements:
Rust",
            report: None,
            kinds: &kinds,
            short_form: false,
            letter_date: LETTER_TEST_DATE,
            requested_language: Some(DocumentLanguage::English),
            company: Some("Remote"),
            role: Some("Developer"),
            focus: None,
            source: None,
            source_url: None,
        };
        let output = compose(
            &request,
            DocumentLanguage::English,
            &resolved_cv("cv.md", cv),
            PreparedInput::Captured(prepared.as_bytes()),
        )
        .unwrap();
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["version"], "documents.algorithm.v7");
        assert_eq!(prompt["documentLanguage"], "english");
        assert_eq!(prompt["requestedLanguage"], "english");
        assert_eq!(prompt["postingLanguage"], Value::Null);
        assert_eq!(
            prompt["preparedParagraphs"],
            json!({
                "status": "captured",
                "bytes": prepared.len(),
                "fingerprint": format!("fnv1a64:{:016x}", fingerprint(prepared.as_bytes())),
                "selected": ["Why Rust"],
            })
        );
        let failed: Value =
            serde_json::from_str(&failure_prompt(&request, DocumentLanguage::German)).unwrap();
        assert_eq!(failed["version"], PROMPT_VERSION);
        assert_eq!(failed["documentLanguage"], "german");
        assert_eq!(failed["requestedLanguage"], "english");
        assert_eq!(failed["postingLanguage"], Value::Null);

        // A CV-only request uses no Prepared Paragraphs; an automatic choice is null.
        let cv_only = vec!["cv".to_owned()];
        let request = Request {
            kinds: &cv_only,
            requested_language: None,
            ..request
        };
        let output = compose(
            &request,
            DocumentLanguage::English,
            &resolved_cv("cv.md", cv),
            PreparedInput::NotConfigured,
        )
        .unwrap();
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["requestedLanguage"], Value::Null);
        assert_eq!(prompt["preparedParagraphs"], Value::Null);
    }

    const INNOSOLV: &str = include_str!("fixtures/examples/innosolv/posting.txt");

    const TECHNOLOGY_CV: &str = "# Alex Example

## Skills

- **Languages**: Python, TypeScript
- **AI tools**: Claude Code, MCP

## Experience

### Software Developer - Initech

- Built internal automation tools in Python and TypeScript.
- Automated code reviews with Claude Code and MCP servers.
- Maintained the team's documentation and onboarding guides.
";

    fn innosolv(report: Option<&Value>, kinds: &[&str]) -> Output {
        let kinds = kinds
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<Vec<_>>();
        compose_english(
            &Request {
                posting: INNOSOLV,
                report,
                kinds: &kinds,
                short_form: false,
                letter_date: LETTER_TEST_DATE,
                requested_language: None,
                company: Some("InnoSolv GmbH"),
                role: Some("Software Developer"),
                focus: None,
                source: None,
                source_url: None,
            },
            "cv.md",
            TECHNOLOGY_CV,
        )
        .unwrap()
    }

    #[test]
    fn direct_cv_requirements_skip_page_chrome_and_the_company_intro() {
        let titles: Vec<_> = innosolv(None, &["cv"])
            .coverage
            .requirements
            .into_iter()
            .map(|requirement| requirement.title)
            .collect();
        for leaked in [
            "Full-time",
            "Practice an interview",
            "Restart Premium",
            "Go to company site",
            "minutes ago",
            "EUR/month",
            "schnell wachsendes Unternehmen",
            "Wir helfen Gebäudedienstleistern",
        ] {
            assert!(
                titles.iter().all(|title| !title.contains(leaked)),
                "{leaked:?} leaked into {titles:#?}"
            );
        }
        assert!(titles
            .iter()
            .any(|title| title.contains("Kundenportal und unsere internen Tools")));
    }

    #[test]
    fn the_opening_names_the_matched_technologies() {
        let output = innosolv(None, &["cover_letter"]);
        let content = &output.documents[0].content;
        assert_eq!(
            content.split("\n\n").nth(5),
            Some(
                "I am applying for the Software Developer position at InnoSolv GmbH. \
                 Your focus on Python, TypeScript and Claude Code matches my experience."
            )
        );
        let letter = output.letter.unwrap();
        assert_eq!(letter.technologies, ["Python", "TypeScript", "Claude Code"]);
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["version"], PROMPT_VERSION);
        assert_eq!(
            prompt["technologies"],
            json!(["Python", "TypeScript", "Claude Code"])
        );
    }

    #[test]
    fn the_saved_path_reads_technologies_from_the_posting_not_the_criteria() {
        let report = json!({"criteria": [
            {"title": "Docker and Kubernetes", "weight": 10, "status": "meets"},
            {"title": "Internal automation tools", "weight": 10, "status": "meets"}
        ]});
        let output = innosolv(Some(&report), &["cv", "cover_letter"]);
        assert_eq!(
            output.letter.unwrap().technologies,
            ["Python", "TypeScript", "Claude Code"]
        );
    }

    #[test]
    fn a_cv_only_generation_records_no_technologies() {
        let output = innosolv(None, &["cv"]);
        assert!(output.letter.is_none());
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["technologies"], json!([]));
        assert!(!output.documents[0].content.contains("Your focus on"));
    }

    #[test]
    fn the_technology_sentence_counts_against_the_budget() {
        let report =
            json!({"criteria": [{"title": "React dashboards", "weight": 10, "status": "meets"}]});
        let posting = "Requirements:\n- Spring Boot, GitHub Actions and Elasticsearch";
        let detail = "with careful reviews and clear notes ".repeat(19);
        let cv = format!(
            "# Alex Example\n\n## Skills\n\n- Spring Boot, GitHub Actions, Elasticsearch\n\n\
            ## Experience\n\n### Engineer - Initech\n\n\
            - Built React dashboards for team one {detail}\n\
            - Built React dashboards for team two {detail}\n\
            - Built React dashboards for team three {detail}"
        );
        let (_, letter) = letter_from(&cv, &report, "", None, None, None);
        assert_eq!((letter.dropped, letter.technologies.len()), (0, 0));
        let (with, letter) = letter_from(&cv, &report, posting, None, None, None);
        assert_eq!(
            letter.technologies,
            ["Spring Boot", "GitHub Actions", "Elasticsearch"]
        );
        assert!(with.contains(
            "Your focus on Spring Boot, GitHub Actions and Elasticsearch matches my experience."
        ));
        assert!(with.split_whitespace().count() <= 400);
        assert_eq!(letter.dropped, 1);
    }
}
