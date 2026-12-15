//! Resolver behaviour at its interface: no IPC and no PostgreSQL.
use super::*;
use crate::setup::{self, Config};
use std::path::Path;

const ENGLISH_CV: &str = "# Alex Example\n\n## Experience\n\n- Built Rust services for the team.\n\n## Skills\n\n- Rust, TypeScript\n";
const GERMAN_CV: &str = "# Nora Linden\n\n## Berufserfahrung\n\n- Entwicklung von Rust-Diensten für das Team.\n\n## Kenntnisse\n\n- Rust, TypeScript\n";
const ENGLISH_POSTING: &str =
    "We are looking for a developer who will work with the team and use our tools for this role.";
const GERMAN_POSTING: &str =
    "Wir suchen eine Entwicklerin für das Team, die mit uns an der Plattform arbeitet und Rust nutzt.";
const UNDETECTED_POSTING: &str = "Rust, TypeScript, PostgreSQL";

/// Primary CV files in a temporary repository and the Settings that name them.
struct Settings {
    directory: tempfile::TempDir,
    config: Config,
}

impl Settings {
    /// Explicit Primary CVs (#81); `None` leaves that language unset.
    fn explicit(english: Option<&str>, german: Option<&str>) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let english = english.map(|text| write(&directory, "english.md", text));
        let german = german.map(|text| write(&directory, "german.md", text));
        let config = config(
            &directory,
            serde_json::json!({
                "englishPrimaryCvPath": english,
                "germanPrimaryCvPath": german,
                "primaryCvsConfigured": true,
            }),
        );
        Self { directory, config }
    }

    /// No Primary CV fields: the first career-material file is the English one.
    fn legacy(first: Option<&str>) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let paths: Vec<_> = first
            .map(|text| write(&directory, "cv.md", text))
            .into_iter()
            .collect();
        let config = config(
            &directory,
            serde_json::json!({ "careerMaterialPaths": paths }),
        );
        assert!(config.uses_legacy_primary_cv());
        Self { directory, config }
    }

    fn path(&self, name: &str) -> String {
        setup::display_path(&self.directory.path().join(name).canonicalize().unwrap())
    }
}

fn write(directory: &tempfile::TempDir, name: &str, text: &str) -> String {
    let path = directory.path().join(name);
    std::fs::write(&path, text).unwrap();
    setup::display_path(&path.canonicalize().unwrap())
}

fn config(directory: &tempfile::TempDir, fields: serde_json::Value) -> Config {
    let mut value = serde_json::json!({
        "repository": setup::display_path(&directory.path().canonicalize().unwrap()),
        "workingDirectory": "",
        "dbHost": "", "dbPort": 0, "dbName": "", "dbUser": "",
    });
    for (key, field) in fields.as_object().unwrap() {
        if !field.is_null() {
            value[key] = field.clone();
        }
    }
    serde_json::from_value(value).unwrap()
}

fn file_name(primary_cv: &PrimaryCv) -> &str {
    Path::new(&primary_cv.path)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
}

#[test]
fn follows_the_posting_language_and_reads_that_primary_cv() {
    let settings = Settings::explicit(Some(ENGLISH_CV), Some(GERMAN_CV));
    let resolution = resolve(&settings.config, GERMAN_POSTING, None, CvSource::Current);
    assert_eq!(resolution.language, DocumentLanguage::German);
    let primary_cv = resolution.primary_cv.unwrap();
    assert_eq!(file_name(&primary_cv), "german.md");
    assert_eq!(primary_cv.text, GERMAN_CV);

    let resolution = resolve(&settings.config, ENGLISH_POSTING, None, CvSource::Current);
    assert_eq!(resolution.language, DocumentLanguage::English);
    assert_eq!(resolution.primary_cv.unwrap().text, ENGLISH_CV);
}

#[test]
fn a_requested_language_overrides_the_posting() {
    let settings = Settings::explicit(Some(ENGLISH_CV), Some(GERMAN_CV));
    let resolution = resolve(
        &settings.config,
        GERMAN_POSTING,
        Some(DocumentLanguage::English),
        CvSource::Current,
    );
    assert_eq!(resolution.language, DocumentLanguage::English);
    assert_eq!(file_name(&resolution.primary_cv.unwrap()), "english.md");
}

#[test]
fn an_undetected_posting_uses_english_when_an_english_primary_cv_is_set_else_german() {
    assert_eq!(posting_language(UNDETECTED_POSTING), None);
    let both = Settings::explicit(Some(ENGLISH_CV), Some(GERMAN_CV));
    let resolution = resolve(&both.config, UNDETECTED_POSTING, None, CvSource::Current);
    assert_eq!(resolution.language, DocumentLanguage::English);

    let german_only = Settings::explicit(None, Some(GERMAN_CV));
    let resolution = resolve(
        &german_only.config,
        UNDETECTED_POSTING,
        None,
        CvSource::Current,
    );
    assert_eq!(resolution.language, DocumentLanguage::German);
    assert_eq!(resolution.primary_cv.unwrap().text, GERMAN_CV);

    // A legacy Evaluation decides by its frozen snapshots, not the live list.
    let legacy = Settings::legacy(None);
    let snapshots = [("cv.md", ENGLISH_CV.as_bytes())];
    let resolution = resolve(
        &legacy.config,
        UNDETECTED_POSTING,
        None,
        CvSource::Frozen(&snapshots),
    );
    assert_eq!(resolution.language, DocumentLanguage::English);
    let resolution = resolve(
        &legacy.config,
        UNDETECTED_POSTING,
        None,
        CvSource::Frozen(&[]),
    );
    assert_eq!(resolution.language, DocumentLanguage::German);
}

#[test]
fn a_missing_primary_cv_names_the_other_language_only_when_it_would_work() {
    let english_only = Settings::explicit(Some(ENGLISH_CV), None);
    let error = resolve(
        &english_only.config,
        GERMAN_POSTING,
        None,
        CvSource::Current,
    )
    .primary_cv
    .unwrap_err();
    assert_eq!(error.code, "primary_cv_missing");
    assert_eq!(
        error.message,
        "No German Primary CV is set. Add one in Settings, or choose English. jobFinder does not translate documents."
    );

    let none = Settings::explicit(None, None);
    let resolution = resolve(&none.config, ENGLISH_POSTING, None, CvSource::Current);
    assert_eq!(resolution.language, DocumentLanguage::English);
    let error = resolution.primary_cv.unwrap_err();
    assert_eq!(error.code, "primary_cv_missing");
    assert_eq!(
        error.message,
        "No English Primary CV is set. Add one in Settings. jobFinder does not translate documents."
    );
}

#[test]
fn a_primary_cv_in_the_other_language_is_a_mismatch() {
    let settings = Settings::explicit(Some(GERMAN_CV), None);
    let error = resolve(&settings.config, ENGLISH_POSTING, None, CvSource::Current)
        .primary_cv
        .unwrap_err();
    assert_eq!(error.code, "primary_cv_language_mismatch");
    assert_eq!(
        error.message,
        "The English Primary CV looks German. Check the file chosen in Settings. jobFinder does not translate documents."
    );
    assert!(primary_cv_looks_like_other_language(
        &settings.config,
        DocumentLanguage::English
    ));
    assert!(!primary_cv_looks_like_other_language(
        &settings.config,
        DocumentLanguage::German
    ));
}

#[test]
fn legacy_settings_use_the_first_career_material_which_must_read_as_english() {
    let settings = Settings::legacy(Some(ENGLISH_CV));
    let primary_cv = resolve(&settings.config, ENGLISH_POSTING, None, CvSource::Current)
        .primary_cv
        .unwrap();
    assert_eq!(primary_cv.path, settings.path("cv.md"));
    assert_eq!(primary_cv.text, ENGLISH_CV);

    let german = Settings::legacy(Some(GERMAN_CV));
    let error = resolve(&german.config, ENGLISH_POSTING, None, CvSource::Current)
        .primary_cv
        .unwrap_err();
    assert_eq!(error.code, "primary_cv_not_english");

    // A frozen legacy Evaluation keeps its first snapshot; later materials
    // never supply wording.
    let snapshots = [
        ("first.md", ENGLISH_CV.as_bytes()),
        (
            "supporting.md",
            "# Other evidence\n\n- Operated Kubernetes.\n".as_bytes(),
        ),
    ];
    let primary_cv = resolve(
        &german.config,
        ENGLISH_POSTING,
        None,
        CvSource::Frozen(&snapshots),
    )
    .primary_cv
    .unwrap();
    assert_eq!(
        primary_cv,
        PrimaryCv {
            path: "first.md".into(),
            text: ENGLISH_CV.into(),
        }
    );
    let error = resolve(&german.config, ENGLISH_POSTING, None, CvSource::Frozen(&[]))
        .primary_cv
        .unwrap_err();
    assert_eq!(error.code, "primary_cv_missing");
}

#[test]
fn a_frozen_source_reads_the_snapshot_and_a_current_source_reads_settings() {
    let settings = Settings::explicit(Some(ENGLISH_CV), Some(GERMAN_CV));
    let english_path = settings.path("english.md");
    let frozen = "# Alex Example\n\n## Experience\n\n- Frozen wording.\n";
    let snapshots = [(english_path.as_str(), frozen.as_bytes())];

    let primary_cv = resolve(
        &settings.config,
        ENGLISH_POSTING,
        None,
        CvSource::Frozen(&snapshots),
    )
    .primary_cv
    .unwrap();
    assert_eq!(primary_cv.path, english_path);
    assert_eq!(primary_cv.text, frozen);
    let current = resolve(&settings.config, ENGLISH_POSTING, None, CvSource::Current)
        .primary_cv
        .unwrap();
    assert_eq!(current.text, ENGLISH_CV);

    // The German Primary CV set now was not frozen with this Evaluation.
    let error = resolve(
        &settings.config,
        GERMAN_POSTING,
        None,
        CvSource::Frozen(&snapshots),
    )
    .primary_cv
    .unwrap_err();
    assert_eq!(error.code, "primary_cv_not_in_evaluation");
    assert_eq!(
        error.message,
        "This Evaluation was started without the German Primary CV now set in Settings. Start a new Evaluation to use it, or choose English."
    );
}

#[test]
fn language_options_use_the_same_resolution() {
    let settings = Settings::explicit(Some(ENGLISH_CV), None);
    assert_eq!(
        language_options(&settings.config, GERMAN_POSTING, CvSource::Current),
        LanguageOptions {
            detected: Some(DocumentLanguage::German),
            selected: DocumentLanguage::German,
            english: None,
            german: Some(
                "No German Primary CV is set. Add one in Settings, or choose English. jobFinder does not translate documents."
            ),
        }
    );

    let both = Settings::explicit(Some(ENGLISH_CV), Some(GERMAN_CV));
    let german_path = both.path("german.md");
    let snapshots = [(german_path.as_str(), GERMAN_CV.as_bytes())];
    assert_eq!(
        language_options(&both.config, UNDETECTED_POSTING, CvSource::Frozen(&snapshots)),
        LanguageOptions {
            detected: None,
            selected: DocumentLanguage::English,
            english: Some(
                "This Evaluation was started without the English Primary CV now set in Settings. Start a new Evaluation to use it, or choose German."
            ),
            german: None,
        }
    );
}
