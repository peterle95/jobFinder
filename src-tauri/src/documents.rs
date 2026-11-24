//! Deterministic document composition.
//!
//! The Primary CV is the only source of wording about the applicant.
//! Requirements select and order existing CV lines; no requirement text,
//! paraphrase, translation, or new fact enters a document. The cover letter
//! adds fixed English sentence patterns and the user-confirmed company details
//! (ADR 0011).

use crate::storage::{GeneratedDocumentInput, StorageError};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

mod matching;
#[cfg(test)]
mod scorecard;
mod technologies;

use matching::{meaningful_tokens, Key, Tokens};

#[cfg(test)]
mod matching_tests;

pub(crate) const PROMPT_VERSION: &str = "documents.algorithm.v3";
pub(crate) const CONTRACT_VERSION: &str = "jobfinder.run.v1";
pub(crate) const MODEL: &str = "jobfinder.algorithm";
pub(crate) const EFFORT: &str = "deterministic";
pub(crate) const PROVIDER: &str = "local";
pub(crate) const ENDPOINT: &str = "local";

const COVERAGE_THRESHOLD: f32 = 0.2;
/// The most CV lines a cover letter quotes.
const LETTER_CV_LINES: usize = 3;
/// The longest cover letter, in characters, that still prints on one page.
/// `scripts/check-cv-pdf.py` prints a letter of exactly this length in its
/// longest form and asserts one A4 page; with the current print stylesheet
/// about 3,000 characters still fit.
const LETTER_CHARACTER_BUDGET: usize = 2_200;
/// The most Matched Technologies the cover letter's opening names.
const LETTER_TECHNOLOGIES: usize = 3;
/// The claim the opening makes about the Matched Technologies. The Primary CV
/// names each of them, so it supports "matches my experience" and nothing
/// stronger (ADR 0011).
const TECHNOLOGY_CLAIM: &str = "matches my experience";
/// A CV line matches the company phrase when it shares this many distinct
/// tokens with it.
const COMPANY_MATCH_TOKENS: usize = 2;

pub(crate) struct Request<'a> {
    pub posting: &'a str,
    pub report: Option<&'a Value>,
    pub snapshots: &'a [(&'a str, &'a [u8])],
    pub kinds: &'a [String],
    pub short_form: bool,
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
    pub prompt: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LetterEvidence {
    /// `company_match`, `company` (no CV line matched the phrase) or `neutral`.
    pub form: &'static str,
    /// The quoted CV lines in letter order.
    pub lines: Vec<LetterLine>,
    /// Requirement lines left out to keep the letter within the budget.
    pub dropped: usize,
    /// The Matched Technologies the opening names, in posting order.
    pub technologies: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LetterLine {
    pub text: String,
    /// The CV entry heading, or the section heading without one.
    pub job: Option<String>,
    /// `company` or `requirement`.
    pub matched: &'static str,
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

pub(crate) fn compose(request: &Request<'_>) -> Result<Output, StorageError> {
    if request.kinds.is_empty() {
        return Err(error("invalid", "At least one document kind is required."));
    }
    let (path, bytes) = request.snapshots.first().ok_or_else(|| {
        error(
        "primary_cv_missing",
        "Add an English Primary CV in Settings. The first career-material file is the Primary CV.",
    )
    })?;
    compose_for_language(request, path, bytes, DocumentLanguage::English, true)
}

pub(crate) fn compose_for_language(
    request: &Request<'_>,
    path: &str,
    bytes: &[u8],
    language: DocumentLanguage,
    legacy: bool,
) -> Result<Output, StorageError> {
    if request.kinds.is_empty() {
        return Err(error("invalid", "At least one document kind is required."));
    }
    let text = primary_cv_text(path, bytes, language, legacy)?;
    if language == DocumentLanguage::German
        && request.kinds.iter().any(|kind| kind == "cover_letter")
    {
        return Err(error(
            "german_cover_letter_unsupported",
            "The built-in generator can make a German CV, but not a German cover letter yet.",
        ));
    }
    let cv = parse_cv(text, language);
    let requirements = match request.report {
        Some(report) => requirements_from_report(report)?,
        None => requirements_from_posting(request.posting)?,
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
    let technologies = if request.kinds.iter().any(|kind| kind == "cover_letter") {
        technologies::matched(&selected_text(request.posting), text, LETTER_TECHNOLOGIES)
    } else {
        Vec::new()
    };
    let mut documents = Vec::with_capacity(request.kinds.len());
    let mut letter = None;
    for kind in request.kinds {
        let content = match kind.as_str() {
            "cv" => cv_content.clone(),
            "cover_letter" => {
                let (content, evidence) = compose_cover_letter(
                    &cv,
                    &requirements,
                    &matcher,
                    LetterCompany {
                        name: request.company,
                        role: request.role,
                        focus: request.focus,
                    },
                    &technologies,
                );
                letter = Some(evidence);
                content
            }
            _ => return Err(error("invalid", "Unknown Generated Document kind.")),
        };
        documents.push(GeneratedDocumentInput {
            kind: kind.clone(),
            content,
        });
    }
    let prompt = build_prompt(
        request,
        path,
        bytes,
        &requirements,
        &coverage,
        &technologies,
    );
    Ok(Output {
        documents,
        coverage,
        letter,
        prompt,
    })
}

fn error(code: &'static str, message: &'static str) -> StorageError {
    StorageError { code, message }
}

// ---------------------------------------------------------------------------
// Primary CV loading and language gate
// ---------------------------------------------------------------------------

pub(crate) fn primary_cv_text<'a>(
    path: &str,
    bytes: &'a [u8],
    selected: DocumentLanguage,
    legacy: bool,
) -> Result<&'a str, StorageError> {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "md" | "markdown" | "txt") {
        return Err(error(
            "primary_cv_unsupported",
            "The Primary CV must be a Markdown (.md) or text (.txt) file. Convert it and select it first in Settings.",
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| {
        error(
        "primary_cv_encoding",
        "The Primary CV is not valid UTF-8 text. Save it as UTF-8 Markdown or text, then retry.",
    )
    })?;
    if legacy && language(text) != Language::English {
        return Err(error(
            "primary_cv_not_english",
            "The Primary CV does not look English. Add an English Primary CV in Settings. jobFinder does not translate documents.",
        ));
    }
    if !legacy && selected.contradicts(explicit_cv_language(text)) {
        let message = match selected {
            DocumentLanguage::English => "The English Primary CV looks German. Check the file chosen in Settings. jobFinder does not translate documents.",
            DocumentLanguage::German => "The German Primary CV looks English. Check the file chosen in Settings. jobFinder does not translate documents.",
        };
        return Err(error("primary_cv_language_mismatch", message));
    }
    Ok(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DocumentLanguage {
    English,
    German,
}

impl DocumentLanguage {
    pub(crate) fn other(self) -> Self {
        match self {
            Self::English => Self::German,
            Self::German => Self::English,
        }
    }

    fn contradicts(self, detected: Option<Self>) -> bool {
        detected == Some(self.other())
    }
}

/// Detect the whole posting, independent of CV headings and requirement extraction.
pub(crate) fn posting_language(text: &str) -> Option<DocumentLanguage> {
    let (mut english, mut german) = (0usize, 0usize);
    for word in text.split(|character: char| !character.is_alphabetic()) {
        let word = word
            .to_lowercase()
            .replace('ä', "a")
            .replace('ö', "o")
            .replace('ü', "u");
        if matches!(word.as_str(), "in" | "an") {
            continue;
        }
        match (
            ENGLISH_STOPWORDS.contains(&word.as_str()),
            GERMAN_STOPWORDS.contains(&word.as_str()),
        ) {
            (true, false) => english += 1,
            (false, true) => german += 1,
            _ => {}
        }
    }
    if english >= 5 && english >= 2 * german {
        Some(DocumentLanguage::English)
    } else if german >= 5 && german >= 2 * english {
        Some(DocumentLanguage::German)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Language {
    English,
    German,
    Unknown,
}

pub(crate) fn language(text: &str) -> Language {
    let (english, german) = cv_heading_counts(text);
    if german > 0 && german >= english {
        return Language::German;
    }
    if english > 0 {
        return Language::English;
    }
    let words: Vec<String> = text
        .split(|character: char| !character.is_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return Language::Unknown;
    }
    let german_hits = words
        .iter()
        .filter(|word| GERMAN_STOPWORDS.contains(&word.as_str()))
        .count();
    let english_hits = words
        .iter()
        .filter(|word| ENGLISH_STOPWORDS.contains(&word.as_str()))
        .count();
    let german_ratio = german_hits as f32 / words.len() as f32;
    let english_ratio = english_hits as f32 / words.len() as f32;
    if german_hits >= 5 && german_ratio > 0.06 {
        Language::German
    } else if english_hits >= 5 && english_ratio > 0.03 {
        Language::English
    } else {
        Language::Unknown
    }
}

fn cv_heading_counts(text: &str) -> (usize, usize) {
    let headings = section_headings(text);
    let german = headings
        .iter()
        .filter(|heading| GERMAN_HEADINGS.contains(&heading.as_str()))
        .count();
    let english = headings
        .iter()
        .filter(|heading| ENGLISH_HEADINGS.contains(&heading.as_str()))
        .count();
    (english, german)
}

fn explicit_cv_language(text: &str) -> Option<DocumentLanguage> {
    let (english, german) = cv_heading_counts(text);
    match (english, german) {
        (0, 0) => posting_language(text),
        (english, 0) if english > 0 => Some(DocumentLanguage::English),
        (0, _) => Some(DocumentLanguage::German),
        (english, german) if english >= 2 * german => Some(DocumentLanguage::English),
        (english, german) if german >= 2 * english => Some(DocumentLanguage::German),
        _ => None,
    }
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

const GERMAN_STOPWORDS: &[&str] = &[
    "der", "die", "das", "und", "mit", "fur", "von", "im", "bei", "den", "dem", "des", "ein",
    "eine", "einer", "eines", "zu", "zur", "zum", "auf", "aus", "als", "ist", "sind", "war",
    "waren", "wird", "werden", "wurde", "wurden", "hat", "haben", "hatte", "hatten", "nicht",
    "oder", "sowie", "ich", "wir", "sie", "ihr", "ihre", "ihren", "diesem", "dieser", "diese",
    "nach", "uber", "unter", "wahrend", "durch", "um", "am", "an",
];

const ENGLISH_STOPWORDS: &[&str] = &[
    "the", "and", "with", "for", "from", "of", "to", "in", "on", "at", "as", "is", "are", "was",
    "were", "be", "been", "this", "that", "these", "those", "you", "your", "we", "our", "they",
    "their", "it", "its", "have", "has", "had", "will", "would", "can", "could", "should", "must",
    "not", "or", "by", "an", "a",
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

fn requirements_from_report(report: &Value) -> Result<Vec<Requirement>, StorageError> {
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
            tokens: meaningful_tokens(title),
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

/// The requirement sentences the evaluation filter selects from the posting,
/// one per line.
fn selected_text(posting: &str) -> String {
    crate::evaluation::filter::prepare(posting)
        .0
        .into_iter()
        .map(|requirement| requirement.text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn requirements_from_posting(posting: &str) -> Result<Vec<Requirement>, StorageError> {
    let (selected, _) = crate::evaluation::filter::prepare(posting);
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
            let tokens = meaningful_tokens(&requirement.text);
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
            let tokens = meaningful_tokens(&block);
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
        (required.is_standalone() || exact || (count >= 2 && coverage >= COVERAGE_THRESHOLD))
            .then_some(coverage)
    }

    fn score(&self, requirement: &Requirement, tokens: &Tokens) -> Option<f32> {
        self.coverage(requirement, tokens)
            .map(|coverage| requirement.weight as f32 * requirement.multiplier * coverage)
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
}

impl Rank {
    fn strongest_first(&self, other: &Self) -> std::cmp::Ordering {
        other
            .matched
            .cmp(&self.matched)
            .then_with(|| other.score.total_cmp(&self.score))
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
        let (score, matches) = score_block(requirements, matcher, &meaningful_tokens(text));
        let matched = !matches.is_empty();
        for requirement in matches {
            add_evidence(&mut coverage, requirement, job.map(str::to_owned), text);
        }
        Rank { score, matched }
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
            items.sort_by(|(left, _), (right, _)| left.strongest_first(right));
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
    ranked.sort_by(|(left, _), (right, _)| left.strongest_first(right));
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
) -> (f32, Vec<usize>) {
    let mut score = 0.0;
    let mut matches = Vec::new();
    for (index, requirement) in requirements.iter().enumerate() {
        if let Some(contribution) = matcher.score(requirement, tokens) {
            score += contribution;
            matches.push(index);
        }
    }
    (score, matches)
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

/// The confirmed company details as the cover letter sees them.
struct LetterCompany<'a> {
    name: Option<&'a str>,
    role: Option<&'a str>,
    focus: Option<&'a str>,
}

/// Composes the cover letter in one of three forms, chosen by the data present
/// (plan section 2.3). Without a confirmed phrase (or without a company name)
/// and without Matched Technologies the letter is the v1 neutral letter, byte
/// for byte, as long as it fits the budget. Matched Technologies add one
/// sentence to the opening paragraph in every form. CV lines are quoted verbatim as list items and never shortened; to
/// stay within `LETTER_CHARACTER_BUDGET` the lowest-ranked requirement lines
/// are dropped while more than one CV line remains.
fn compose_cover_letter(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    company: LetterCompany<'_>,
    technologies: &[&str],
) -> (String, LetterEvidence) {
    fn present(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }
    let name = present(company.name);
    let role = present(company.role);
    let opening = match (role, name) {
        (Some(role), Some(company)) => {
            format!("I am applying for the {role} position at {company}.")
        }
        (Some(role), None) => format!("I am applying for the {role} position."),
        (None, Some(company)) => format!("I am applying for a position at {company}."),
        (None, None) => "I am applying for the advertised position.".to_owned(),
    };
    let opening = match technology_sentence(technologies) {
        Some(sentence) => format!("{opening} {sentence}"),
        None => opening,
    };
    let phrase = name.zip(present(company.focus));
    let company_line = phrase.and_then(|(_, focus)| company_line(cv, matcher, focus));
    let limit = LETTER_CV_LINES - usize::from(company_line.is_some());
    let mut lines = top_bullets(
        cv,
        requirements,
        matcher,
        limit,
        company_line.as_ref().map(|line| line.text.as_str()),
    );
    let signature = cv.name();
    let summary = summary_text(cv);
    let mut dropped = 0;
    loop {
        let letter = render_letter(
            &opening,
            phrase,
            company_line.as_ref(),
            &lines,
            summary.as_deref(),
            signature.as_deref(),
        );
        let quoted = lines.len() + usize::from(company_line.is_some());
        if letter.chars().count() <= LETTER_CHARACTER_BUDGET || quoted <= 1 || lines.is_empty() {
            let form = match (phrase, &company_line) {
                (Some(_), Some(_)) => "company_match",
                (Some(_), None) => "company",
                (None, _) => "neutral",
            };
            return (
                letter,
                LetterEvidence {
                    form,
                    lines: company_line.into_iter().chain(lines).collect(),
                    dropped,
                    technologies: technologies.iter().map(|name| (*name).to_owned()).collect(),
                },
            );
        }
        lines.pop();
        dropped += 1;
    }
}

/// "Your focus on a, b and c matches my experience." for the first
/// `LETTER_TECHNOLOGIES` names; `None` without any.
fn technology_sentence(names: &[&str]) -> Option<String> {
    let names = &names[..names.len().min(LETTER_TECHNOLOGIES)];
    let list = match names {
        [] => return None,
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    Some(format!("Your focus on {list} {TECHNOLOGY_CLAIM}."))
}

fn render_letter(
    opening: &str,
    phrase: Option<(&str, &str)>,
    company_line: Option<&LetterLine>,
    lines: &[LetterLine],
    summary: Option<&str>,
    signature: Option<&str>,
) -> String {
    let list = |lines: &[&LetterLine]| {
        lines
            .iter()
            .map(|line| format!("- {}", line.text))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let requirement_lines = lines.iter().collect::<Vec<_>>();
    let mut paragraphs = vec!["Dear Hiring Team,".to_owned(), opening.to_owned()];
    match phrase {
        Some((company, focus)) => {
            let subject = paragraph_start(company);
            match company_line {
                Some(line) => {
                    paragraphs.push(format!(
                        "{subject} {focus}. That is close to work I have already done:"
                    ));
                    paragraphs.push(list(&[line]));
                    if !requirement_lines.is_empty() {
                        paragraphs.push(
                            "The requirements in the posting also match my experience:".to_owned(),
                        );
                        paragraphs.push(list(&requirement_lines));
                    }
                }
                None => {
                    paragraphs.push(format!(
                        "{subject} {focus}, and I would like to contribute to that work."
                    ));
                    if !requirement_lines.is_empty() {
                        paragraphs.push(
                            "The requirements in the posting match my experience:".to_owned(),
                        );
                        paragraphs.push(list(&requirement_lines));
                    } else if let Some(summary) = summary {
                        paragraphs.push(summary.to_owned());
                    }
                }
            }
            paragraphs.push(format!(
                "I would welcome the chance to discuss how I can contribute at {company}."
            ));
        }
        None => {
            if requirement_lines.is_empty() {
                if let Some(summary) = summary {
                    paragraphs.push(summary.to_owned());
                }
            } else {
                paragraphs.push("My experience includes:".to_owned());
                paragraphs.push(list(&requirement_lines));
            }
        }
    }
    paragraphs.push("Thank you for considering my application.".to_owned());
    match signature {
        Some(name) => paragraphs.push(format!("Kind regards,\n{name}")),
        None => paragraphs.push("Kind regards,".to_owned()),
    }
    format!("{}\n", paragraphs.join("\n\n"))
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
fn letter_bullets(cv: &Cv) -> Vec<(Option<String>, &str)> {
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
                for line in &entry.lines {
                    if let Line::Bullet(bullet, _) = line {
                        bullets.push((job.clone(), bullet.as_str()));
                    }
                }
            }
        }
    }
    bullets
}

/// The CV line that shares at least `COMPANY_MATCH_TOKENS` distinct tokens with
/// the company phrase and the highest summed token weight; ties go to the line
/// that comes first in the CV.
fn company_line(cv: &Cv, matcher: &Matcher, focus: &str) -> Option<LetterLine> {
    let phrase = meaningful_tokens(focus);
    let mut best: Option<(f32, LetterLine)> = None;
    for (job, text) in letter_bullets(cv) {
        let tokens = meaningful_tokens(text);
        let shared = tokens.keys.intersection(&phrase.keys).collect::<Vec<_>>();
        if shared.len() < COMPANY_MATCH_TOKENS {
            continue;
        }
        let weight: f32 = shared.into_iter().map(|token| matcher.weight(token)).sum();
        if best.as_ref().is_none_or(|(top, _)| weight > *top) {
            best = Some((
                weight,
                LetterLine {
                    text: text.to_owned(),
                    job,
                    matched: "company",
                    requirement: None,
                },
            ));
        }
    }
    best.map(|(_, line)| line)
}

/// The best requirement-matched CV lines, highest score first and ties in CV
/// order, without duplicates and without the company-matched line.
fn top_bullets(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    limit: usize,
    exclude: Option<&str>,
) -> Vec<LetterLine> {
    let mut selected: Vec<(f32, usize, LetterLine)> = Vec::new();
    for (order, (job, text)) in letter_bullets(cv).into_iter().enumerate() {
        let tokens = meaningful_tokens(text);
        let (score, matches) = score_block(requirements, matcher, &tokens);
        if matches.is_empty() {
            continue;
        }
        let requirement = best_requirement(requirements, matcher, &tokens, &matches);
        selected.push((
            score,
            order,
            LetterLine {
                text: text.to_owned(),
                job,
                matched: "requirement",
                requirement: Some(requirements[requirement].title.clone()),
            },
        ));
    }
    selected.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut seen = BTreeSet::new();
    if let Some(exclude) = exclude {
        seen.insert(exclude.to_owned());
    }
    selected
        .into_iter()
        .filter(|(_, _, line)| seen.insert(line.text.clone()))
        .map(|(_, _, line)| line)
        .take(limit)
        .collect()
}

/// Of the requirements a line matches, the one contributing most to its
/// score; the first in requirement order on a tie.
fn best_requirement(
    requirements: &[Requirement],
    matcher: &Matcher,
    tokens: &Tokens,
    matches: &[usize],
) -> usize {
    let score = |index: usize| {
        matcher
            .score(&requirements[index], tokens)
            .unwrap_or_default()
    };
    let mut best = matches[0];
    let mut top = score(best);
    for &index in &matches[1..] {
        let candidate = score(index);
        if candidate > top {
            best = index;
            top = candidate;
        }
    }
    best
}

fn summary_text(cv: &Cv) -> Option<String> {
    for section in &cv.sections {
        if section.kind != SectionKind::Summary {
            continue;
        }
        if let Content::Free(lines) = &section.content {
            let text = lines
                .iter()
                .filter_map(Line::text)
                .collect::<Vec<_>>()
                .join(" ");
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_owned());
            }
        }
    }
    None
}

impl Cv {
    fn name(&self) -> Option<String> {
        for line in &self.header {
            if let Line::Heading(1, value, _) = line {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
        self.header.iter().find_map(|line| match line {
            Line::Text(value)
                if !value.contains('@') && !value.contains("http") && !value.contains(':') =>
            {
                Some(value.trim().to_owned())
            }
            _ => None,
        })
    }
}

// ---------------------------------------------------------------------------
// Provenance
// ---------------------------------------------------------------------------

fn build_prompt(
    request: &Request<'_>,
    path: &str,
    bytes: &[u8],
    requirements: &[Requirement],
    coverage: &Coverage,
    technologies: &[&str],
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
        "technologies": technologies,
    })
    .to_string()
}

/// The provenance record of a generation that failed before `compose` could
/// build its prompt, so the failed Run still records what was requested,
/// including the confirmed company details.
pub(crate) fn failure_prompt(request: &Request<'_>) -> String {
    json!({
        "version": PROMPT_VERSION,
        "origin": origin(request),
        "kinds": request.kinds,
        "shortForm": request.cv_short_form(),
        "company": request.company,
        "role": request.role,
        "focus": request.focus,
        "source": request.source,
        "sourceUrl": request.source_url,
    })
    .to_string()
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

    fn compose_with(report: &Value, kinds: &[&str]) -> Output {
        compose_with_posting(
            report,
            kinds,
            "Requirements:\nReact and TypeScript\nREST APIs and automated tests",
        )
    }

    fn compose_with_posting(report: &Value, kinds: &[&str], posting: &str) -> Output {
        let bytes = CV.as_bytes();
        let snapshots = [("cv.md", bytes)];
        let kinds = kinds
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<Vec<_>>();
        compose(&Request {
            posting,
            report: Some(report),
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company: Some("Acme"),
            role: Some("Frontend Developer"),
            focus: None,
            source: None,
            source_url: None,
        })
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
            let output = compose(&Request {
                posting: "Required:\n- React\n\nPreferred:\n- Rust",
                report,
                snapshots: &[("cv.md", primary.as_bytes())],
                kinds: &["cv".into()],
                short_form: false,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            })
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
                snapshots: &[("cv.md", primary.as_bytes())],
                kinds: &["cv".into(), "cover_letter".into()],
                short_form: true,
                company: None,
                role: None,
                focus: None,
                source: None,
                source_url: None,
            };
            let short = compose(&request).unwrap();
            let lines: Vec<_> = short.documents[0]
                .content
                .lines()
                .filter(|line| !line.is_empty())
                .collect();
            assert_eq!(lines, expected);
            let full = compose(&Request {
                short_form: false,
                ..request
            })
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
        let output = compose(&Request {
            posting: "Requirements:\nRust",
            report: None,
            snapshots: &[("cv.txt", primary.as_bytes())],
            kinds: &["cv".into()],
            short_form: false,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
        .unwrap();
        assert!(output.documents[0].content.contains("Rust"));
        assert!(output.documents[0].content.contains("Rust, Kubernetes"));
    }

    #[test]
    fn cover_letter_uses_templates_and_selected_evidence() {
        let output = compose_with(&report(), &["cover_letter"]);
        let letter = &output.documents[0].content;
        assert!(letter.contains("Dear Hiring Team,"));
        assert!(letter.contains("I am applying for the Frontend Developer position at Acme."));
        assert!(letter.contains("- Built reusable React and TypeScript components"));
        assert!(letter.contains("Thank you for considering my application."));
        assert!(letter.contains("Kind regards,\nAlex Example"));
        assert!(!letter.contains("Kubernetes"));
        assert!(!letter.contains("Experience building React applications"));
        let evidence: Vec<_> = letter
            .lines()
            .filter_map(|line| line.strip_prefix("- "))
            .collect();
        assert_eq!(evidence.len(), 3);
        assert!(
            evidence.iter().all(|sentence| CV.contains(sentence)),
            "evidence wording is verbatim"
        );
    }

    #[test]
    fn neutral_letter_is_byte_identical_to_v1() {
        // Captured from the v1 generator before the company forms existed.
        const V1: &str = "Dear Hiring Team,\n\nI am applying for the Frontend Developer position at Acme.\n\nMy experience includes:\n\n- Built reusable React and TypeScript components for a customer portal.\n- Integrated REST APIs into backend microservices.\n- Wrote Playwright end-to-end tests.\n\nThank you for considering my application.\n\nKind regards,\nAlex Example\n";
        // The usual posting names React and TypeScript, which the CV names
        // too; a posting without listed technologies gives no technology
        // sentence, and the letter is the v1 letter.
        let output = compose_with_posting(&report(), &["cover_letter"], "");
        assert_eq!(output.documents[0].content, V1);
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
                    "requirement",
                    Some("Frontend Developer - Acme"),
                    Some("Experience building React applications with TypeScript")
                ),
                (
                    "requirement",
                    Some("Frontend Developer - Acme"),
                    Some(API_AND_TESTING)
                ),
                (
                    "requirement",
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
        assert_eq!(
            content,
            V1.replace(" position at Acme.", " position."),
            "no company name, no company paragraph"
        );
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
        let snapshots = [("cv.md", cv.as_bytes())];
        let kinds = vec!["cover_letter".to_owned()];
        let output = compose(&Request {
            posting,
            report: Some(report),
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company,
            role,
            focus,
            source: None,
            source_url: None,
        })
        .unwrap();
        let content = output.documents[0].content.clone();
        (content, output.letter.unwrap())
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
        assert_eq!(
            content,
            "Dear Hiring Team,\n\n\
             I am applying for the Frontend Developer position at Acme.\n\n\
             Acme builds React and TypeScript tools for customer portals. That is close to work I have already done:\n\n\
             - Built reusable React and TypeScript components for a customer portal.\n\n\
             The requirements in the posting also match my experience:\n\n\
             - Integrated REST APIs into backend microservices.\n\
             - Wrote Playwright end-to-end tests.\n\n\
             I would welcome the chance to discuss how I can contribute at Acme.\n\n\
             Thank you for considering my application.\n\n\
             Kind regards,\nAlex Example\n"
        );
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
                    "company",
                    "Built reusable React and TypeScript components for a customer portal.",
                    None
                ),
                (
                    "requirement",
                    "Integrated REST APIs into backend microservices.",
                    Some(API_AND_TESTING)
                ),
                (
                    "requirement",
                    "Wrote Playwright end-to-end tests.",
                    Some(API_AND_TESTING)
                ),
            ],
            "the company-matched line, the strongest requirement line, is not repeated"
        );
        assert_eq!(
            letter.lines[0].job.as_deref(),
            Some("Frontend Developer - Acme")
        );
        // A company line need not match any requirement.
        let (content, letter) = letter_for(
            CV,
            &report(),
            Some("Acme"),
            None,
            Some("turns sales data into decisions"),
        );
        assert!(content.contains(
            "Acme turns sales data into decisions. That is close to work I have already done:\n\n- Analysed sales data with SQL.\n\n"
        ));
        assert_eq!(letter.lines.len(), 3);
        assert_eq!(
            letter.lines[0].job.as_deref(),
            Some("Business Analyst - Beta")
        );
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
        assert_eq!(
            content,
            "Dear Hiring Team,\n\n\
             I am applying for the Frontend Developer position at Acme.\n\n\
             Acme makes accounting software for small firms, and I would like to contribute to that work.\n\n\
             The requirements in the posting match my experience:\n\n\
             - Built reusable React and TypeScript components for a customer portal.\n\
             - Integrated REST APIs into backend microservices.\n\
             - Wrote Playwright end-to-end tests.\n\n\
             I would welcome the chance to discuss how I can contribute at Acme.\n\n\
             Thank you for considering my application.\n\n\
             Kind regards,\nAlex Example\n"
        );
        assert_eq!(letter.form, "company");
        assert!(letter
            .lines
            .iter()
            .all(|line| line.matched == "requirement"));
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
        assert!(!content.contains("Maintained the company platform"));
    }

    #[test]
    fn equally_strong_company_matches_resolve_by_cv_order() {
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
        let padding = "with careful reviews and clear notes ".repeat(20);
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
            assert!(content.chars().count() <= LETTER_CHARACTER_BUDGET, "{form}");
            assert_eq!(
                letter.lines.len() + letter.dropped,
                LETTER_CV_LINES,
                "{form}"
            );
            assert!(letter.dropped > 0, "{form}");
            for line in &letter.lines {
                assert!(
                    content.contains(&format!("- {}\n", line.text)),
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
        // A single line over the budget is kept whole rather than shortened.
        let cv = format!(
            "# Alex Example\n\n## Experience\n\n### Engineer - Initech\n\n- Built React dashboards {}\n",
            padding.repeat(3)
        );
        let (content, letter) = letter_for(&cv, &report, None, None, None);
        assert!(content.chars().count() > LETTER_CHARACTER_BUDGET);
        assert_eq!((letter.lines.len(), letter.dropped), (1, 0));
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
        assert!(content.contains("\n\n1\\. FC Example makes accounting software, and"));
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
    fn secondary_materials_never_supply_wording_and_empty_bullet_jobs_are_retained() {
        let primary = "# Alex Example\n\n## Experience\n\n### Current role\n2023 - present\n\n### Earlier role\n- Built Rust services.\n\n## Projects\n\n### Unrelated project\n- Designed posters.\n";
        let secondary = "# Other evidence\n\n## Experience\n\n- Operated Kubernetes clusters.\n";
        let report =
            json!({"criteria": [{"title": "Kubernetes", "weight": 100, "status": "meets"}]});
        let snapshots = [
            ("primary.md", primary.as_bytes()),
            ("supporting.md", secondary.as_bytes()),
        ];
        let output = compose(&Request {
            posting: "",
            report: Some(&report),
            snapshots: &snapshots,
            kinds: &["cv".into(), "cover_letter".into()],
            short_form: false,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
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
    fn missing_company_and_role_use_neutral_opening() {
        let bytes = CV.as_bytes();
        let snapshots = [("cv.md", bytes)];
        let kinds = vec!["cover_letter".to_owned()];
        let output = compose(&Request {
            posting: "",
            report: Some(&report()),
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
        .unwrap();
        assert!(output.documents[0]
            .content
            .contains("I am applying for the advertised position."));
    }

    #[test]
    fn german_primary_cv_is_blocked() {
        let german = "# Alex Beispiel\n\n## Berufserfahrung\n\n### Entwickler - Firma\n\n- Entwicklung von React-Anwendungen mit TypeScript.\n";
        let bytes = german.as_bytes();
        let snapshots = [("cv.md", bytes)];
        let kinds = vec!["cv".to_owned()];
        let error = compose(&Request {
            posting: "Requirements:\nReact",
            report: None,
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
        .err()
        .unwrap();
        assert_eq!(error.code, "primary_cv_not_english");
    }

    #[test]
    fn missing_primary_cv_is_blocked() {
        let kinds = vec!["cv".to_owned()];
        let error = compose(&Request {
            posting: "Requirements:\nReact",
            report: None,
            snapshots: &[],
            kinds: &kinds,
            short_form: false,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
        .err()
        .unwrap();
        assert_eq!(error.code, "primary_cv_missing");
    }

    #[test]
    fn direct_requirements_use_heading_weights_and_select_cv_lines() {
        let posting = "Requirements:\nReact and TypeScript\nREST APIs\nNice to have:\nKubernetes";
        let bytes = CV.as_bytes();
        let snapshots = [("cv.md", bytes)];
        let kinds = vec!["cv".to_owned()];
        let output = compose(&Request {
            posting,
            report: None,
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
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
        let bytes = CV.as_bytes();
        let snapshots = [("cv.md", bytes)];
        let kinds = vec!["cover_letter".to_owned()];
        let request = Request {
            posting: "Requirements:\nReact and TypeScript",
            report: None,
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company: Some("Contoso"),
            role: Some("Data Engineer"),
            focus: Some("builds analytics for retailers"),
            source: Some("website"),
            source_url: Some("https://contoso.example/about"),
        };
        let output = compose(&request).unwrap();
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
        for prompt in [output.prompt, failure_prompt(&request)] {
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
    fn the_technology_sentence_names_up_to_three() {
        assert_eq!(technology_sentence(&[]), None);
        for (names, sentence) in [
            (
                &["Python"][..],
                "Your focus on Python matches my experience.",
            ),
            (
                &["Python", "TypeScript"][..],
                "Your focus on Python and TypeScript matches my experience.",
            ),
            (
                &["Python", "TypeScript", "Claude Code"][..],
                "Your focus on Python, TypeScript and Claude Code matches my experience.",
            ),
            (
                &["Python", "TypeScript", "Claude Code", "MCP"][..],
                "Your focus on Python, TypeScript and Claude Code matches my experience.",
            ),
        ] {
            assert_eq!(
                technology_sentence(names).as_deref(),
                Some(sentence),
                "{names:?}"
            );
        }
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
        let snapshots = [("cv.md", TECHNOLOGY_CV.as_bytes())];
        let kinds = kinds
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<Vec<_>>();
        compose(&Request {
            posting: INNOSOLV,
            report,
            snapshots: &snapshots,
            kinds: &kinds,
            short_form: false,
            company: Some("InnoSolv GmbH"),
            role: Some("Software Developer"),
            focus: None,
            source: None,
            source_url: None,
        })
        .unwrap()
    }

    #[test]
    fn the_opening_names_the_matched_technologies() {
        let output = innosolv(None, &["cover_letter"]);
        let content = &output.documents[0].content;
        assert_eq!(
            content.split("\n\n").nth(1),
            Some(
                "I am applying for the Software Developer position at InnoSolv GmbH. \
                 Your focus on Python, TypeScript and Claude Code matches my experience."
            )
        );
        let letter = output.letter.unwrap();
        assert_eq!(letter.technologies, ["Python", "TypeScript", "Claude Code"]);
        let prompt: Value = serde_json::from_str(&output.prompt).unwrap();
        assert_eq!(prompt["version"], "documents.algorithm.v3");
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
        let cv_with = |extra: usize| {
            let padding = "with careful reviews and clear notes ".repeat(12);
            let padding = padding.trim_end();
            let bullets = (1..=3)
                .map(|index| {
                    let tail = if index == 3 {
                        "s".repeat(extra)
                    } else {
                        String::new()
                    };
                    format!("- Built React dashboards for team {index} {padding}{tail}")
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "# Alex Example\n\n## Skills\n\n- Spring Boot, GitHub Actions, Elasticsearch\n\n\
                 ## Experience\n\n### Engineer - Initech\n\n{bullets}\n"
            )
        };
        let (short, letter) = letter_from(&cv_with(0), &report, "", None, None, None);
        assert_eq!(letter.dropped, 0);
        let length = short.chars().count();
        assert!(length < LETTER_CHARACTER_BUDGET);
        // Pad the last quoted line so the letter without technologies is
        // exactly at the budget.
        let cv = cv_with(LETTER_CHARACTER_BUDGET - length);
        let (without, letter) = letter_from(&cv, &report, "", None, None, None);
        assert_eq!(without.chars().count(), LETTER_CHARACTER_BUDGET);
        assert_eq!((letter.dropped, letter.technologies.len()), (0, 0));
        let (with, letter) = letter_from(&cv, &report, posting, None, None, None);
        assert_eq!(
            letter.technologies,
            ["Spring Boot", "GitHub Actions", "Elasticsearch"]
        );
        assert!(with.contains(
            "Your focus on Spring Boot, GitHub Actions and Elasticsearch matches my experience."
        ));
        assert!(with.chars().count() <= LETTER_CHARACTER_BUDGET);
        assert_eq!(letter.dropped, 1);
    }
}
