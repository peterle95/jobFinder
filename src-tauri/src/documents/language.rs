//! Document Language and Primary CV resolution.
//!
//! One place decides the Document Language of a generation and which Primary
//! CV supplies its wording, for saved Evaluations (the frozen snapshots) and
//! direct drafts (the file set in Settings now). Composition receives the
//! result and never reads snapshots or Settings itself.

use super::{error, section_headings, ENGLISH_HEADINGS, GERMAN_HEADINGS};
use crate::setup::{self, Config};
use crate::sources;
use crate::storage::StorageError;
use serde::Serialize;
use std::collections::BTreeSet;
use DocumentLanguage::{English, German};

#[cfg(test)]
mod tests;

/// Where the Primary CV comes from.
#[derive(Clone, Copy)]
pub(crate) enum CvSource<'a> {
    /// A saved Evaluation's frozen snapshots, as `(source path, bytes)`.
    Frozen(&'a [(&'a str, &'a [u8])]),
    /// The file set in Settings now, for direct drafts.
    Current,
}

/// The Primary CV that supplies a generation's wording, already checked
/// against its Document Language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrimaryCv {
    pub path: String,
    pub text: String,
}

pub(crate) struct Resolution {
    pub language: DocumentLanguage,
    /// Why no document can be written in `language`; the message names the
    /// other language when that one would work.
    pub primary_cv: Result<PrimaryCv, StorageError>,
}

/// The Document Language: the requested override, else the posting's language,
/// else English when an English Primary CV is set, else German. Then the
/// Primary CV for it from `source`.
pub(crate) fn resolve(
    config: &Config,
    posting: &str,
    requested: Option<DocumentLanguage>,
    source: CvSource<'_>,
) -> Resolution {
    let language =
        requested.unwrap_or_else(|| suggested_language(config, posting_language(posting), source));
    Resolution {
        language,
        primary_cv: with_alternative(language, primary_cv(config, source, language), || {
            primary_cv(config, source, language.other()).is_ok()
        }),
    }
}

/// What the Document Language control offers: the detected and selected
/// language, and why each language cannot be chosen (`None` when it can).
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct LanguageOptions {
    pub detected: Option<DocumentLanguage>,
    pub selected: DocumentLanguage,
    pub english: Option<&'static str>,
    pub german: Option<&'static str>,
}

pub(crate) fn language_options(
    config: &Config,
    posting: &str,
    source: CvSource<'_>,
) -> LanguageOptions {
    let detected = posting_language(posting);
    let english = primary_cv(config, source, English).map(|_| ());
    let german = primary_cv(config, source, German).map(|_| ());
    let english_usable = english.is_ok();
    let german_usable = german.is_ok();
    LanguageOptions {
        detected,
        selected: suggested_language(config, detected, source),
        english: with_alternative(English, english, || german_usable)
            .err()
            .map(|error| error.message),
        german: with_alternative(German, german, || english_usable)
            .err()
            .map(|error| error.message),
    }
}

/// Whether the Primary CV set in Settings for `language` reads as the other
/// language.
pub(crate) fn primary_cv_looks_like_other_language(
    config: &Config,
    language: DocumentLanguage,
) -> bool {
    matches!(
        primary_cv(config, CvSource::Current, language),
        Err(StorageError {
            code: "primary_cv_language_mismatch",
            ..
        })
    )
}

fn suggested_language(
    config: &Config,
    detected: Option<DocumentLanguage>,
    source: CvSource<'_>,
) -> DocumentLanguage {
    detected.unwrap_or_else(|| {
        let english_set = match source {
            CvSource::Frozen(snapshots) if config.uses_legacy_primary_cv() => !snapshots.is_empty(),
            _ => primary_cv_path(config, English).is_some(),
        };
        if english_set {
            English
        } else {
            German
        }
    })
}

fn primary_cv_path(config: &Config, language: DocumentLanguage) -> Option<&str> {
    match language {
        English if config.uses_legacy_primary_cv() => config.career_material_paths.first(),
        English => config.english_primary_cv_path.as_ref(),
        German => config.german_primary_cv_path.as_ref(),
    }
    .map(String::as_str)
}

fn primary_cv(
    config: &Config,
    source: CvSource<'_>,
    language: DocumentLanguage,
) -> Result<PrimaryCv, StorageError> {
    // With no Primary CV fields in Settings (#81), the first career-material
    // file is the English Primary CV, and it must read as English.
    let legacy = language == English && config.uses_legacy_primary_cv();
    let (path, text) = match source {
        // A frozen legacy Evaluation keeps its first snapshot as the English
        // Primary CV even if the live list changes.
        CvSource::Frozen(snapshots) if legacy => {
            let (path, bytes) = *snapshots
                .first()
                .ok_or_else(|| missing_cv(language, false))?;
            (
                path.to_owned(),
                primary_cv_text(path, bytes, language, legacy)?.to_owned(),
            )
        }
        CvSource::Frozen(snapshots) => {
            let configured =
                primary_cv_path(config, language).ok_or_else(|| missing_cv(language, false))?;
            let (path, bytes) = *snapshots
                .iter()
                .find(|(path, _)| {
                    setup::same_path(std::path::Path::new(configured), std::path::Path::new(path))
                })
                .ok_or_else(|| not_frozen(language, false))?;
            (
                path.to_owned(),
                primary_cv_text(path, bytes, language, legacy)?.to_owned(),
            )
        }
        CvSource::Current => {
            let path =
                primary_cv_path(config, language).ok_or_else(|| missing_cv(language, false))?;
            let snapshot =
                sources::snapshot_primary_cv(config, path).map_err(|error| StorageError {
                    code: "primary_cv_unavailable",
                    message: error.message,
                })?;
            let text = primary_cv_text(&snapshot.source_path, &snapshot.content, language, legacy)?
                .to_owned();
            (snapshot.source_path, text)
        }
    };
    Ok(PrimaryCv { path, text })
}

fn missing_cv(language: DocumentLanguage, alternative: bool) -> StorageError {
    let message = match (language, alternative) {
        (English, false) => "No English Primary CV is set. Add one in Settings. jobFinder does not translate documents.",
        (English, true) => "No English Primary CV is set. Add one in Settings, or choose German. jobFinder does not translate documents.",
        (German, false) => "No German Primary CV is set. Add one in Settings. jobFinder does not translate documents.",
        (German, true) => "No German Primary CV is set. Add one in Settings, or choose English. jobFinder does not translate documents.",
    };
    error("primary_cv_missing", message)
}

fn not_frozen(language: DocumentLanguage, alternative: bool) -> StorageError {
    let message = match (language, alternative) {
        (English, false) => "This Evaluation was started without the English Primary CV now set in Settings. Start a new Evaluation to use it.",
        (English, true) => "This Evaluation was started without the English Primary CV now set in Settings. Start a new Evaluation to use it, or choose German.",
        (German, false) => "This Evaluation was started without the German Primary CV now set in Settings. Start a new Evaluation to use it.",
        (German, true) => "This Evaluation was started without the German Primary CV now set in Settings. Start a new Evaluation to use it, or choose English.",
    };
    error("primary_cv_not_in_evaluation", message)
}

fn with_alternative<T>(
    language: DocumentLanguage,
    result: Result<T, StorageError>,
    other_usable: impl FnOnce() -> bool,
) -> Result<T, StorageError> {
    result.map_err(|error| match error.code {
        "primary_cv_missing" => missing_cv(language, other_usable()),
        "primary_cv_not_in_evaluation" => not_frozen(language, other_usable()),
        _ => error,
    })
}

// ---------------------------------------------------------------------------
// Primary CV loading and language gate
// ---------------------------------------------------------------------------

fn primary_cv_text<'a>(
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
    if legacy && text_language(text) != Some(English) {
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

/// Short phrases need less text than a whole posting, but still need two
/// distinct German function words or common company-description verbs,
/// and no uniquely English function words.
pub(crate) fn has_german_wording(text: &str) -> bool {
    if posting_language(text) == Some(DocumentLanguage::German) {
        return true;
    }
    let words: BTreeSet<_> = text
        .split(|ch: char| !ch.is_alphabetic())
        .map(|word| {
            word.to_lowercase()
                .replace('ä', "a")
                .replace('ö', "o")
                .replace('ü', "u")
        })
        .collect();
    !words.iter().any(|word| {
        ENGLISH_STOPWORDS.contains(&word.as_str()) && !GERMAN_STOPWORDS.contains(&word.as_str())
    }) && words
        .iter()
        .filter(|word| {
            let word = word.as_str();
            !ENGLISH_STOPWORDS.contains(&word)
                && (GERMAN_STOPWORDS.contains(&word)
                    || matches!(
                        word,
                        "entwickelt"
                            | "entwickeln"
                            | "bietet"
                            | "bieten"
                            | "unterstutzt"
                            | "unterstutzen"
                    ))
        })
        .take(2)
        .count()
        == 2
}

/// The language a CV or company text is written in: section headings first,
/// then function words. `None` when neither is clear.
pub(crate) fn text_language(text: &str) -> Option<DocumentLanguage> {
    let (english, german) = cv_heading_counts(text);
    if german > 0 && german >= english {
        return Some(German);
    }
    if english > 0 {
        return Some(English);
    }
    let words: Vec<String> = text
        .split(|character: char| !character.is_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return None;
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
        Some(German)
    } else if english_hits >= 5 && english_ratio > 0.03 {
        Some(English)
    } else {
        None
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
