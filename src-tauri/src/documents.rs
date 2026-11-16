//! Deterministic document composition.
//!
//! The Primary CV is the only wording source. Requirements select and order
//! existing CV lines; no requirement text, paraphrase, translation, or new fact
//! enters a document.

use crate::storage::{GeneratedDocumentInput, StorageError};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PROMPT_VERSION: &str = "documents.algorithm.v1";
pub(crate) const CONTRACT_VERSION: &str = "jobfinder.run.v1";
pub(crate) const MODEL: &str = "jobfinder.algorithm";
pub(crate) const EFFORT: &str = "deterministic";
pub(crate) const PROVIDER: &str = "local";
pub(crate) const ENDPOINT: &str = "local";

const COVERAGE_THRESHOLD: f32 = 0.2;

pub(crate) struct Request<'a> {
    pub posting: &'a str,
    pub report: Option<&'a Value>,
    pub snapshots: &'a [(&'a str, &'a [u8])],
    pub kinds: &'a [String],
    /// Confirmed company details (`storage::validate_company_context`).
    pub company: Option<&'a str>,
    pub role: Option<&'a str>,
    /// Completes "{company} ..."; recorded now, used by the letter from plan
    /// step 9.
    pub focus: Option<&'a str>,
    pub source: Option<&'a str>,
    pub source_url: Option<&'a str>,
}

pub(crate) struct Output {
    pub documents: Vec<GeneratedDocumentInput>,
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "only tests read coverage until the generation explanation (plan step 11) records it"
        )
    )]
    pub coverage: Coverage,
    pub prompt: String,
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
    let text = primary_cv_text(path, bytes)?;
    let cv = parse_cv(&text);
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
    let (cv_content, coverage) = compose_cv(&cv, &requirements, &matcher);
    let mut documents = Vec::with_capacity(request.kinds.len());
    for kind in request.kinds {
        let content = match kind.as_str() {
            "cv" => cv_content.clone(),
            "cover_letter" => {
                compose_cover_letter(&cv, &requirements, &matcher, request.company, request.role)
            }
            _ => return Err(error("invalid", "Unknown Generated Document kind.")),
        };
        documents.push(GeneratedDocumentInput {
            kind: kind.clone(),
            content,
        });
    }
    let prompt = build_prompt(request, path, bytes, &requirements, &coverage);
    Ok(Output {
        documents,
        coverage,
        prompt,
    })
}

fn error(code: &'static str, message: &'static str) -> StorageError {
    StorageError { code, message }
}

// ---------------------------------------------------------------------------
// Primary CV loading and language gate
// ---------------------------------------------------------------------------

fn primary_cv_text(path: &str, bytes: &[u8]) -> Result<String, StorageError> {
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
    match language(text) {
        Language::English => Ok(text.to_owned()),
        Language::German | Language::Unknown => Err(error(
            "primary_cv_not_english",
            "The Primary CV does not look English. Add an English Primary CV in Settings. jobFinder does not translate documents.",
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Language {
    English,
    German,
    Unknown,
}

pub(crate) fn language(text: &str) -> Language {
    let headings: Vec<String> = section_headings(text);
    let german = headings
        .iter()
        .filter(|heading| GERMAN_HEADINGS.contains(&heading.as_str()))
        .count();
    let english = headings
        .iter()
        .filter(|heading| ENGLISH_HEADINGS.contains(&heading.as_str()))
        .count();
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
            Line::Heading(_, value) => Some(normalize_heading(&value)),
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
    Heading(u8, String),
    Bullet(String),
    Text(String),
}

fn parse_lines(text: &str) -> Vec<Line> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.chars().count() >= 3
            && line
                .chars()
                .all(|character| matches!(character, '-' | '*' | '_'))
        {
            continue;
        }
        if let Some((level, value)) = markdown_heading(line) {
            lines.push(Line::Heading(level, value));
        } else if let Some(value) = bullet(line) {
            lines.push(Line::Bullet(value));
        } else {
            lines.push(Line::Text(line.to_owned()));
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
    heading: String,
    kind: SectionKind,
    content: Content,
}

enum Content {
    Free(Vec<Line>),
    Skills {
        intro: Vec<Line>,
        groups: Vec<SkillGroup>,
    },
    Entries(Vec<Entry>),
}

struct Entry {
    heading: Option<String>,
    before: Vec<Line>,
    bullets: Vec<String>,
    after: Vec<Line>,
}

struct SkillGroup {
    prefix: Option<String>,
    items: Vec<String>,
}

fn parse_cv(text: &str) -> Cv {
    let lines = parse_lines(text);
    let mut first_section = None;
    let mut seen_name = false;
    for (index, line) in lines.iter().enumerate() {
        if let Line::Heading(level, _) = line {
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
        let Line::Heading(_, heading) = &lines[index] else {
            index += 1;
            continue;
        };
        let heading = heading.clone();
        let kind = classify_section(&heading);
        let content_start = index + 1;
        let mut end = content_start;
        while end < lines.len() {
            if let Line::Heading(level, _) = &lines[end] {
                if *level <= 2 {
                    break;
                }
            }
            end += 1;
        }
        let content = parse_content(kind, &lines[content_start..end]);
        sections.push(Section {
            heading,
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

fn parse_content(kind: SectionKind, lines: &[Line]) -> Content {
    match kind {
        SectionKind::Skills => {
            let mut intro = Vec::new();
            let mut groups = Vec::new();
            for line in lines {
                match line {
                    Line::Bullet(value) | Line::Text(value) => {
                        groups.push(parse_skill_group(value))
                    }
                    other => intro.push(other.clone()),
                }
            }
            Content::Skills { intro, groups }
        }
        SectionKind::Experience | SectionKind::Projects => {
            let mut entries: Vec<Entry> = Vec::new();
            let mut current: Option<Entry> = None;
            for line in lines {
                match line {
                    Line::Heading(_, heading) => {
                        if let Some(entry) = current.take() {
                            entries.push(entry);
                        }
                        current = Some(Entry {
                            heading: Some(heading.clone()),
                            before: Vec::new(),
                            bullets: Vec::new(),
                            after: Vec::new(),
                        });
                    }
                    Line::Bullet(value) => {
                        let entry = current.get_or_insert_with(|| Entry {
                            heading: None,
                            before: Vec::new(),
                            bullets: Vec::new(),
                            after: Vec::new(),
                        });
                        entry.bullets.push(value.clone());
                    }
                    Line::Text(value) => {
                        let entry = current.get_or_insert_with(|| Entry {
                            heading: None,
                            before: Vec::new(),
                            bullets: Vec::new(),
                            after: Vec::new(),
                        });
                        if entry.bullets.is_empty() {
                            entry.before.push(Line::Text(value.clone()));
                        } else {
                            entry.after.push(Line::Text(value.clone()));
                        }
                    }
                }
            }
            if let Some(entry) = current {
                entries.push(entry);
            }
            Content::Entries(entries)
        }
        _ => Content::Free(lines.to_vec()),
    }
}

fn parse_skill_group(text: &str) -> SkillGroup {
    let text = text.trim();
    let colon = text.find(':').filter(|index| {
        *index <= 80 && !text[..*index].contains(',') && !text[..*index].contains("http")
    });
    let (prefix, rest) = match colon {
        Some(index) => (
            Some(text[..=index].trim().to_owned()),
            text[index + 1..].trim(),
        ),
        None => (None, text),
    };
    let items = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split([',', ';', '·', '|'])
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    };
    SkillGroup { prefix, items }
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
    tokens: BTreeSet<String>,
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
    document_frequency: BTreeMap<String, usize>,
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
            for token in tokens {
                *matcher.document_frequency.entry(token).or_default() += 1;
            }
        }
        matcher
    }

    fn weight(&self, token: &str) -> f32 {
        let frequency = *self.document_frequency.get(token).unwrap_or(&0) as f32;
        (((self.blocks as f32) + 1.0) / (frequency + 1.0)).ln() + 1.0
    }

    fn coverage(&self, requirement: &Requirement, tokens: &BTreeSet<String>) -> f32 {
        if requirement.tokens.is_empty() {
            return 0.0;
        }
        let total: f32 = requirement
            .tokens
            .iter()
            .map(|token| self.weight(token))
            .sum();
        if total <= 0.0 {
            return 0.0;
        }
        let matched: f32 = requirement
            .tokens
            .intersection(tokens)
            .map(|token| self.weight(token))
            .sum();
        matched / total
    }

    fn score(&self, requirement: &Requirement, tokens: &BTreeSet<String>) -> f32 {
        requirement.weight as f32 * requirement.multiplier * self.coverage(requirement, tokens)
    }

    fn matches(&self, requirement: &Requirement, tokens: &BTreeSet<String>) -> bool {
        requirement.eligible && self.coverage(requirement, tokens) >= COVERAGE_THRESHOLD
    }
}

fn cv_blocks(cv: &Cv) -> Vec<String> {
    let mut blocks = Vec::new();
    collect_line_text(&cv.header, &mut blocks);
    for section in &cv.sections {
        match &section.content {
            Content::Free(lines) => collect_line_text(lines, &mut blocks),
            Content::Skills { intro, groups } => {
                collect_line_text(intro, &mut blocks);
                for group in groups {
                    blocks.extend(group.items.iter().cloned());
                }
            }
            Content::Entries(entries) => {
                for entry in entries {
                    collect_line_text(&entry.before, &mut blocks);
                    blocks.extend(entry.bullets.iter().cloned());
                    collect_line_text(&entry.after, &mut blocks);
                }
            }
        }
    }
    blocks
}

fn collect_line_text(lines: &[Line], blocks: &mut Vec<String>) {
    for line in lines {
        match line {
            Line::Heading(_, value) | Line::Text(value) | Line::Bullet(value) => {
                blocks.push(value.clone())
            }
        }
    }
}

fn meaningful_tokens(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut current = String::new();
    for character in text.chars() {
        if character.is_alphanumeric() || matches!(character, '+' | '#' | '.' | '/' | '-') {
            current.push(character.to_ascii_lowercase());
        } else {
            flush_token(&mut current, &mut result);
        }
    }
    flush_token(&mut current, &mut result);
    result
}

fn flush_token(current: &mut String, result: &mut BTreeSet<String>) {
    if current.is_empty() {
        return;
    }
    let raw = current.trim_end_matches('.').to_owned();
    current.clear();
    for token in expand_token(&raw) {
        if !STOPWORDS.contains(&token.as_str()) {
            result.insert(token);
        }
    }
}

fn expand_token(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut tokens = BTreeSet::new();
    let mut add = |value: &str| {
        let value = value.trim_matches('.').to_owned();
        if value.is_empty() {
            return;
        }
        if let Some(canonical) = canonical(&value) {
            tokens.insert(canonical.to_owned());
        } else {
            tokens.insert(value);
        }
    };
    add(raw);
    for part in raw.split(['.', '/', '-']) {
        add(part);
    }
    tokens.into_iter().collect()
}

fn canonical(token: &str) -> Option<&'static str> {
    Some(match token {
        "reactjs" | "react.js" => "react",
        "ts" => "typescript",
        "nodejs" | "node.js" => "node",
        "restful" | "restapi" | "restapis" => "rest",
        "apis" => "api",
        "ci/cd" => "ci",
        "postgres" => "postgresql",
        "k8s" => "kubernetes",
        "front-end" => "frontend",
        "back-end" => "backend",
        "full-stack" => "fullstack",
        "cpp" => "c++",
        "csharp" => "c#",
        "dotnet" => ".net",
        "golang" => "go",
        "teamwork" => "team",
        "communication" => "communicate",
        "collaboration" => "collaborate",
        "tests" | "testing" | "tested" | "automated" | "unit" | "e2e" | "end-to-end" | "tdd" => {
            "test"
        }
        "integration" | "integrations" | "integrating" | "integrated" => "integrate",
        _ => return None,
    })
}

const STOPWORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "and",
    "or",
    "of",
    "to",
    "in",
    "on",
    "for",
    "with",
    "from",
    "by",
    "as",
    "at",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "this",
    "that",
    "these",
    "those",
    "you",
    "your",
    "yours",
    "we",
    "our",
    "us",
    "they",
    "their",
    "it",
    "its",
    "will",
    "would",
    "can",
    "could",
    "should",
    "must",
    "have",
    "has",
    "had",
    "do",
    "does",
    "did",
    "not",
    "no",
    "if",
    "then",
    "than",
    "so",
    "such",
    "via",
    "per",
    "into",
    "over",
    "under",
    "about",
    "after",
    "before",
    "between",
    "during",
    "through",
    "across",
    "including",
    "include",
    "includes",
    "experience",
    "experienced",
    "years",
    "year",
    "strong",
    "good",
    "great",
    "excellent",
    "solid",
    "proven",
    "demonstrated",
    "knowledge",
    "understanding",
    "familiarity",
    "ability",
    "skills",
    "skill",
    "proficiency",
    "proficient",
    "expertise",
    "hands-on",
    "required",
    "requirement",
    "requirements",
    "preferred",
    "nice",
    "bonus",
    "plus",
    "optional",
    "essential",
    "minimum",
    "must-have",
    "responsibilities",
    "responsibility",
    "role",
    "position",
    "job",
    "work",
    "working",
    "works",
    "company",
    "companies",
    "environment",
    "environments",
    "application",
    "applications",
    "platform",
    "platforms",
    "service",
    "services",
    "system",
    "systems",
    "solution",
    "solutions",
    "tool",
    "tools",
    "technology",
    "technologies",
    "develop",
    "development",
    "developing",
    "developed",
    "build",
    "building",
    "built",
    "maintain",
    "maintaining",
    "maintained",
    "create",
    "creating",
    "created",
    "implement",
    "implementing",
    "implemented",
    "use",
    "using",
    "used",
    "support",
    "supporting",
    "supported",
    "help",
    "helping",
    "ensure",
    "ensuring",
    "deliver",
    "delivering",
    "delivered",
    "manage",
    "managing",
    "managed",
    "lead",
    "leading",
    "led",
    "write",
    "writing",
    "written",
    "wrote",
    "collaborate",
    "collaborating",
    "collaborated",
];

// ---------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------

struct SelectedBullet {
    index: usize,
    text: String,
    score: f32,
    matches: Vec<usize>,
}

fn compose_cv(cv: &Cv, requirements: &[Requirement], matcher: &Matcher) -> (String, Coverage) {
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
    let mut blocks = Vec::new();
    render_header(cv, &mut blocks);
    for section in &cv.sections {
        let content = match &section.content {
            Content::Free(lines) => {
                for line in lines {
                    let text = match line {
                        Line::Heading(_, text) | Line::Bullet(text) | Line::Text(text) => text,
                    };
                    let (_, matches) = score_block(requirements, matcher, &meaningful_tokens(text));
                    for requirement in matches {
                        add_evidence(
                            &mut coverage,
                            requirement,
                            Some(section.heading.clone()),
                            text,
                        );
                    }
                }
                render_lines(lines)
            }
            Content::Skills { intro, groups } => {
                let mut rendered = render_lines(intro);
                for group in groups {
                    let mut kept: Vec<(String, f32, Vec<usize>)> = group
                        .items
                        .iter()
                        .filter_map(|item| {
                            let tokens = meaningful_tokens(item);
                            let (score, matches) = score_block(requirements, matcher, &tokens);
                            (!matches.is_empty()).then(|| (item.clone(), score, matches))
                        })
                        .collect();
                    if kept.is_empty() {
                        continue;
                    }
                    kept.sort_by(|left, right| right.1.total_cmp(&left.1));
                    let line = match &group.prefix {
                        Some(prefix) => {
                            format!(
                                "- {} {}",
                                prefix,
                                kept.iter()
                                    .map(|(item, _, _)| item.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        }
                        None => format!(
                            "- {}",
                            kept.iter()
                                .map(|(item, _, _)| item.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    };
                    rendered.push(line);
                    for (item, _, matches) in &kept {
                        for requirement in matches {
                            add_evidence(&mut coverage, *requirement, None, item);
                        }
                    }
                }
                rendered
            }
            Content::Entries(entries) => {
                let mut rendered = Vec::new();
                for entry in entries {
                    let mut selected = Vec::new();
                    for (index, bullet) in entry.bullets.iter().enumerate() {
                        let tokens = meaningful_tokens(bullet);
                        let (score, matches) = score_block(requirements, matcher, &tokens);
                        if !matches.is_empty() {
                            selected.push(SelectedBullet {
                                index,
                                text: bullet.clone(),
                                score,
                                matches,
                            });
                        }
                    }
                    selected.sort_by(|left, right| {
                        right
                            .score
                            .partial_cmp(&left.score)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then_with(|| left.index.cmp(&right.index))
                    });
                    selected.truncate(6);
                    if selected.is_empty() && section.kind == SectionKind::Experience {
                        if let Some(first) = entry.bullets.first() {
                            selected.push(SelectedBullet {
                                index: 0,
                                text: first.clone(),
                                score: 0.0,
                                matches: Vec::new(),
                            });
                        }
                    }
                    if selected.is_empty() && section.kind != SectionKind::Experience {
                        continue;
                    }
                    for bullet in &selected {
                        for requirement in &bullet.matches {
                            add_evidence(
                                &mut coverage,
                                *requirement,
                                entry
                                    .heading
                                    .clone()
                                    .or_else(|| Some(section.heading.clone())),
                                &bullet.text,
                            );
                        }
                    }
                    let mut entry_blocks = Vec::new();
                    if let Some(heading) = &entry.heading {
                        entry_blocks.push(format!("### {heading}"));
                    }
                    let before = render_lines(&entry.before);
                    if !before.is_empty() {
                        entry_blocks.push(before.join("\n"));
                    }
                    if !selected.is_empty() {
                        entry_blocks.push(
                            selected
                                .iter()
                                .map(|bullet| format!("- {}", bullet.text))
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                    }
                    let after = render_lines(&entry.after);
                    if !after.is_empty() {
                        entry_blocks.push(after.join("\n"));
                    }
                    if !entry_blocks.is_empty() {
                        rendered.push(entry_blocks.join("\n\n"));
                    }
                }
                rendered
            }
        };
        if content.iter().all(|line| line.trim().is_empty()) {
            continue;
        }
        blocks.push(format!(
            "## {}\n\n{}",
            section.heading,
            content.join("\n\n")
        ));
    }
    (format!("{}\n", blocks.join("\n\n").trim()), coverage)
}

fn score_block(
    requirements: &[Requirement],
    matcher: &Matcher,
    tokens: &BTreeSet<String>,
) -> (f32, Vec<usize>) {
    let mut score = 0.0;
    let mut matches = Vec::new();
    for (index, requirement) in requirements.iter().enumerate() {
        if matcher.matches(requirement, tokens) {
            score += matcher.score(requirement, tokens);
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

fn render_header(cv: &Cv, blocks: &mut Vec<String>) {
    let mut rendered = Vec::new();
    for line in &cv.header {
        match line {
            Line::Heading(level, value) => {
                rendered.push(format!("{} {value}", "#".repeat(*level as usize)))
            }
            Line::Bullet(value) => rendered.push(format!("- {value}")),
            Line::Text(value) => rendered.push(value.clone()),
        }
    }
    if !rendered.is_empty() {
        blocks.push(rendered.join("\n"));
    }
}

fn render_lines(lines: &[Line]) -> Vec<String> {
    let mut rendered = Vec::new();
    let mut paragraph = Vec::new();
    for line in lines {
        match line {
            Line::Heading(level, value) => {
                if !paragraph.is_empty() {
                    rendered.push(paragraph.join(" "));
                    paragraph.clear();
                }
                rendered.push(format!("{} {value}", "#".repeat(*level as usize)));
            }
            Line::Bullet(value) => {
                if !paragraph.is_empty() {
                    rendered.push(paragraph.join(" "));
                    paragraph.clear();
                }
                rendered.push(format!("- {value}"));
            }
            Line::Text(value) => paragraph.push(value.clone()),
        }
    }
    if !paragraph.is_empty() {
        rendered.push(paragraph.join(" "));
    }
    rendered
}

fn compose_cover_letter(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    company: Option<&str>,
    role: Option<&str>,
) -> String {
    let mut paragraphs = vec!["Dear Hiring Team,".to_owned()];
    let opening = match (
        role.map(str::trim).filter(|value| !value.is_empty()),
        company.map(str::trim).filter(|value| !value.is_empty()),
    ) {
        (Some(role), Some(company)) => {
            format!("I am applying for the {role} position at {company}.")
        }
        (Some(role), None) => format!("I am applying for the {role} position."),
        (None, Some(company)) => format!("I am applying for a position at {company}."),
        (None, None) => "I am applying for the advertised position.".to_owned(),
    };
    paragraphs.push(opening);
    let bullets = top_bullets(cv, requirements, matcher, 3);
    if bullets.is_empty() {
        if let Some(summary) = summary_text(cv) {
            paragraphs.push(summary);
        }
    } else {
        paragraphs.push("My experience includes:".to_owned());
        paragraphs.push(
            bullets
                .iter()
                .map(|bullet| format!("- {bullet}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    paragraphs.push("Thank you for considering my application.".to_owned());
    match cv.name() {
        Some(name) => paragraphs.push(format!("Kind regards,\n{name}")),
        None => paragraphs.push("Kind regards,".to_owned()),
    }
    format!("{}\n", paragraphs.join("\n\n"))
}

fn top_bullets(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    limit: usize,
) -> Vec<String> {
    let mut selected: Vec<(f32, usize, String)> = Vec::new();
    let mut order = 0;
    for section in &cv.sections {
        if !matches!(
            section.kind,
            SectionKind::Experience | SectionKind::Projects
        ) {
            continue;
        }
        if let Content::Entries(entries) = &section.content {
            for entry in entries {
                for bullet in &entry.bullets {
                    let tokens = meaningful_tokens(bullet);
                    let (score, matches) = score_block(requirements, matcher, &tokens);
                    if !matches.is_empty() {
                        selected.push((score, order, bullet.clone()));
                    }
                    order += 1;
                }
            }
        }
    }
    selected.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut seen = BTreeSet::new();
    selected
        .into_iter()
        .filter(|(_, _, text)| seen.insert(text.clone()))
        .map(|(_, _, text)| text)
        .take(limit)
        .collect()
}

fn summary_text(cv: &Cv) -> Option<String> {
    for section in &cv.sections {
        if section.kind != SectionKind::Summary {
            continue;
        }
        if let Content::Free(lines) = &section.content {
            let text = lines
                .iter()
                .filter_map(|line| match line {
                    Line::Text(value) | Line::Bullet(value) | Line::Heading(_, value) => {
                        Some(value.as_str())
                    }
                })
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
            if let Line::Heading(1, value) = line {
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
                    "title": "Experience with REST APIs and automated tests",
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
        let bytes = CV.as_bytes();
        let snapshots = [("cv.md", bytes)];
        let kinds = kinds
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<Vec<_>>();
        compose(&Request {
            posting: "Requirements:\nReact and TypeScript\nREST APIs and automated tests",
            report: Some(report),
            snapshots: &snapshots,
            kinds: &kinds,
            company: Some("Acme"),
            role: Some("Frontend Developer"),
            focus: None,
            source: None,
            source_url: None,
        })
        .unwrap()
    }

    #[test]
    fn selects_existing_bullets_and_never_copies_requirements() {
        let output = compose_with(&report(), &["cv"]);
        let cv = &output.documents[0].content;
        assert!(cv.contains("Built reusable React and TypeScript components"));
        assert!(cv.contains("Integrated REST APIs"));
        assert!(cv.contains("Wrote Playwright end-to-end tests"));
        assert!(!cv.contains("Managed stakeholder workshops"));
        assert!(!cv.contains("Experience building React applications"));
        assert!(!cv.contains("Kubernetes"));
        assert!(cv.contains("### Frontend Developer - Acme"));
        assert!(
            cv.contains("### Business Analyst - Beta"),
            "employment history stays visible"
        );
        assert!(
            cv.contains("Analysed sales data with SQL"),
            "a job with no match keeps one context bullet"
        );
        assert!(!cv.contains("Experience with REST APIs and automated tests"));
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
    fn skills_keep_only_matching_items() {
        let output = compose_with(&report(), &["cv"]);
        let cv = &output.documents[0].content;
        let frontend = cv
            .lines()
            .find(|line| line.contains("**Frontend**"))
            .unwrap();
        assert!(frontend.contains("React"));
        assert!(frontend.contains("TypeScript"));
        assert!(!frontend.contains("Next.js"));
        let quality = cv
            .lines()
            .find(|line| line.contains("**Quality**"))
            .unwrap();
        assert!(quality.contains("Unit tests"));
        assert!(quality.contains("TDD"));
        assert!(!quality.contains("ESLint"));
        assert!(
            !cv.contains("**DevOps**"),
            "Docker does not match an eligible requirement"
        );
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
    fn plain_text_skill_lists_are_filtered_too() {
        let primary =
            "Alex Example\n\nSkills\nRust, Kubernetes\n\nExperience\n- Built Rust services.\n";
        let output = compose(&Request {
            posting: "Requirements:\nRust",
            report: None,
            snapshots: &[("cv.txt", primary.as_bytes())],
            kinds: &["cv".into()],
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
        })
        .unwrap();
        assert!(output.documents[0].content.contains("Rust"));
        assert!(!output.documents[0].content.contains("Kubernetes"));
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
        assert!(!cv.contains("Unrelated project"));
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
}
