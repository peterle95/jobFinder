//! Frozen document execution for saved Evaluations and ephemeral direct drafts.
//! Callers own input capture/storage and retain their operation guard through persistence.
#[cfg(test)]
use crate::operation_tests;
use crate::{
    active_operation::Operation,
    documents,
    documents::DocumentLanguage::{self, English, German},
    opencode,
    setup::{self, Config},
    sources, storage,
};

pub(crate) fn document_language(
    config: &Config,
    posting: &str,
    requested: Option<DocumentLanguage>,
) -> DocumentLanguage {
    requested
        .unwrap_or_else(|| suggested_language(config, documents::posting_language(posting), None))
}

fn suggested_language(
    config: &Config,
    detected: Option<DocumentLanguage>,
    frozen: Option<&[SnapshotRef<'_>]>,
) -> DocumentLanguage {
    detected.unwrap_or_else(|| {
        let english_set = match frozen {
            Some(snapshots) if config.uses_legacy_primary_cv() => !snapshots.is_empty(),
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

fn missing_cv(language: DocumentLanguage, alternative: bool) -> storage::StorageError {
    let message = match (language, alternative) {
        (English, false) => "No English Primary CV is set. Add one in Settings. jobFinder does not translate documents.",
        (English, true) => "No English Primary CV is set. Add one in Settings, or choose German. jobFinder does not translate documents.",
        (German, false) => "No German Primary CV is set. Add one in Settings. jobFinder does not translate documents.",
        (German, true) => "No German Primary CV is set. Add one in Settings, or choose English. jobFinder does not translate documents.",
    };
    storage::StorageError {
        code: "primary_cv_missing",
        message,
    }
}

fn not_frozen(language: DocumentLanguage, alternative: bool) -> storage::StorageError {
    let message = match (language, alternative) {
        (English, false) => "This Evaluation was started without the English Primary CV now set in Settings. Start a new Evaluation to use it.",
        (English, true) => "This Evaluation was started without the English Primary CV now set in Settings. Start a new Evaluation to use it, or choose German.",
        (German, false) => "This Evaluation was started without the German Primary CV now set in Settings. Start a new Evaluation to use it.",
        (German, true) => "This Evaluation was started without the German Primary CV now set in Settings. Start a new Evaluation to use it, or choose English.",
    };
    storage::StorageError {
        code: "primary_cv_not_in_evaluation",
        message,
    }
}

fn with_alternative<T>(
    language: DocumentLanguage,
    result: Result<T, storage::StorageError>,
    other_usable: impl FnOnce() -> bool,
) -> Result<T, storage::StorageError> {
    result.map_err(|error| match error.code {
        "primary_cv_missing" => missing_cv(language, other_usable()),
        "primary_cv_not_in_evaluation" => not_frozen(language, other_usable()),
        _ => error,
    })
}

type SnapshotRef<'a> = (&'a str, &'a [u8]);

pub(crate) fn frozen_primary_cv<'a>(
    config: &Config,
    snapshots: &[SnapshotRef<'a>],
    language: DocumentLanguage,
) -> Result<SnapshotRef<'a>, storage::StorageError> {
    let legacy = language == English && config.uses_legacy_primary_cv();
    let (path, bytes) = if legacy {
        // With no Primary CV fields in Settings (#81), the first frozen
        // snapshot stays the English Primary CV even if the live list changes.
        snapshots
            .first()
            .copied()
            .ok_or_else(|| missing_cv(language, false))?
    } else {
        let configured =
            primary_cv_path(config, language).ok_or_else(|| missing_cv(language, false))?;
        snapshots
            .iter()
            .copied()
            .find(|(path, _)| {
                setup::same_path(std::path::Path::new(configured), std::path::Path::new(path))
            })
            .ok_or_else(|| not_frozen(language, false))?
    };
    documents::primary_cv_text(path, bytes, language, legacy)?;
    Ok((path, bytes))
}

fn capture_primary_cv(
    config: &Config,
    language: DocumentLanguage,
) -> Result<sources::SourceSnapshot, storage::StorageError> {
    let path = primary_cv_path(config, language).ok_or_else(|| missing_cv(language, false))?;
    let snapshot =
        sources::snapshot_primary_cv(config, path).map_err(|error| storage::StorageError {
            code: "primary_cv_unavailable",
            message: error.message,
        })?;
    documents::primary_cv_text(
        &snapshot.source_path,
        &snapshot.content,
        language,
        config.uses_legacy_primary_cv(),
    )?;
    Ok(snapshot)
}

pub(crate) fn capture_direct_primary_cv(
    config: &Config,
    language: DocumentLanguage,
) -> Result<sources::SourceSnapshot, storage::StorageError> {
    with_alternative(language, capture_primary_cv(config, language), || {
        capture_primary_cv(config, language.other()).is_ok()
    })
}

#[derive(serde::Serialize)]
pub(crate) struct LanguageOptions {
    detected: Option<DocumentLanguage>,
    selected: DocumentLanguage,
    english: Option<&'static str>,
    german: Option<&'static str>,
}

pub(crate) fn language_options(
    config: &Config,
    posting: &str,
    snapshots: Option<&[storage::Snapshot]>,
) -> LanguageOptions {
    let detected = documents::posting_language(posting);
    let frozen = snapshots.map(|snapshots| {
        snapshots
            .iter()
            .map(|snapshot| (snapshot.source_path.as_str(), snapshot.content.as_slice()))
            .collect::<Vec<_>>()
    });
    let check = |language| match &frozen {
        Some(snapshots) => frozen_primary_cv(config, snapshots, language).map(|_| ()),
        None => capture_primary_cv(config, language).map(|_| ()),
    };
    let english = check(English);
    let german = check(German);
    let english_usable = english.is_ok();
    let german_usable = german.is_ok();
    let selected = suggested_language(config, detected, frozen.as_deref());
    LanguageOptions {
        detected,
        selected,
        english: with_alternative(English, english, || german_usable)
            .err()
            .map(|error| error.message),
        german: with_alternative(German, german, || english_usable)
            .err()
            .map(|error| error.message),
    }
}

pub(crate) enum Origin<'a> {
    Evaluation {
        posting: &'a str,
        report: &'a serde_json::Value,
        snapshots: &'a [storage::Snapshot],
        prepared_paragraphs: Option<&'a [u8]>,
    },
    Direct {
        posting: &'a str,
        snapshots: &'a [sources::SourceSnapshot],
    },
}

enum Failure {
    WorkingDirectory,
    Request,
    Cancelled,
    OpenCode,
    Provider,
    Output,
}

impl Origin<'_> {
    fn error(&self, failure: Failure) -> storage::StorageError {
        let saved = matches!(self, Self::Evaluation { .. });
        let (code, message) = match (failure, saved) {
            (Failure::WorkingDirectory, true) => ("unavailable", "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry."),
            (Failure::WorkingDirectory, false) => ("unavailable", "The document operation could not complete. Verify the working directory is writable and has available disk space, then retry."),
            (Failure::Request, true) => ("invalid", "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying."),
            (Failure::Request, false) => ("invalid", "The document request is invalid. Review the posting text, source paths, and kinds before retrying."),
            (Failure::Cancelled, true) => ("cancelled", "Document generation was cancelled. Existing content remains unchanged."),
            (Failure::Cancelled, false) => ("cancelled", "Document generation was cancelled. No documents were generated."),
            (Failure::OpenCode, true) => ("opencode_unavailable", "OpenCode could not be reached. Check its readiness in Settings, then retry; existing documents and edits are preserved."),
            (Failure::OpenCode, false) => ("opencode_unavailable", "OpenCode could not be reached. Check its readiness in Settings, then retry."),
            (Failure::Provider, true) => ("provider_error", "The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry; existing documents and edits are preserved."),
            (Failure::Provider, false) => ("provider_error", "The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry."),
            (Failure::Output, true) => ("invalid", "Generated Documents could not be validated. Keep existing content and retry generation from the accepted Evaluation."),
            (Failure::Output, false) => ("invalid", "Generated documents could not be validated. Retry generation from the posting and sources."),
        };
        storage::StorageError { code, message }
    }
}

/// A Document Generator: the component that writes a CV or cover letter.
/// Commands, storage and the UI never branch on it; `execute` holds the only
/// choice between the two implementations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Generator {
    /// The built-in algorithm in `documents.rs`; it runs on this device.
    Algorithm,
    /// The external OpenCode agent with its own provider configuration.
    OpenCode,
}

impl Generator {
    const ALL: [Self; 2] = [Self::Algorithm, Self::OpenCode];

    /// The id carried by generation requests.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Algorithm => "algorithm",
            Self::OpenCode => "opencode",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|generator| generator.id() == id)
    }

    /// The requested generator; else the configured default; else the shipping
    /// default. An unknown requested id is the fixed `invalid` request error.
    pub(crate) fn resolve(
        requested: Option<&str>,
        config: Option<&Config>,
    ) -> Result<Self, storage::StorageError> {
        let id = requested
            .or(config.map(|config| config.document_generator.as_str()))
            .unwrap_or(setup::DEFAULT_DOCUMENT_GENERATOR);
        Self::from_id(id).ok_or_else(storage::invalid_request)
    }

    /// Whether this generator can run now. The built-in generator needs nothing
    /// beyond the saved configuration, which the commands check afterwards.
    pub(crate) async fn check_readiness(self) -> Result<(), storage::StorageError> {
        match self {
            Self::Algorithm => Ok(()),
            Self::OpenCode => {
                let diagnostic = opencode::diagnostic().await;
                if diagnostic.status != "ready" {
                    return Err(storage::StorageError {
                        code: "opencode_unavailable",
                        message: diagnostic.message,
                    });
                }
                Ok(())
            }
        }
    }
}

/// What a generator produced before the shared acceptance handoff.
struct Produced {
    /// `Err` is an adapter request rejection before execution; it fabricates no Run.
    attempt: Result<storage::GenerationAttempt, storage::StorageError>,
    /// A terminal failure the generator observed, applied unless cancellation wins.
    failure: Option<(&'static str, &'static str, storage::StorageError)>,
    /// The generator itself observed the cancellation.
    cancelled: bool,
    /// Materialized snapshots, removed after acceptance.
    workspace: Option<tempfile::TempDir>,
}

/// Run the chosen generator on captured inputs, settle cancellation and cleanup,
/// then return exactly the requested documents.
pub(crate) async fn execute(
    config: &Config,
    generator: Generator,
    origin: Origin<'_>,
    kinds: &[String],
    company: Option<&storage::CompanyContext>,
    short_form: bool,
    requested_language: Option<DocumentLanguage>,
    operation: &Operation<'_>,
) -> Result<storage::GenerationAttempt, storage::StorageError> {
    let started = std::time::Instant::now();
    let (posting, report, snapshots, prefix): (_, _, Vec<SnapshotRef<'_>>, _) = match &origin {
        Origin::Evaluation {
            posting,
            report,
            snapshots,
            ..
        } => (
            *posting,
            Some(*report),
            snapshots
                .iter()
                .map(|s| (s.source_path.as_str(), s.content.as_slice()))
                .collect(),
            "jobfinder-frozen-documents-",
        ),
        Origin::Direct { posting, snapshots } => (
            *posting,
            None,
            snapshots
                .iter()
                .map(|s| (s.source_path.as_str(), s.content.as_slice()))
                .collect(),
            "jobfinder-direct-documents-",
        ),
    };
    // The opt-in posting excerpt belongs to the built-in German letter only.
    let company_without_excerpt = company
        .filter(|company| {
            generator == Generator::OpenCode
                && company.source.as_deref() == Some(crate::company::GERMAN_EXCERPT_SOURCE)
        })
        .map(|company| storage::CompanyContext {
            name: company.name.clone(),
            role: company.role.clone(),
            focus: None,
            source: None,
            source_url: None,
        });
    let inputs = Inputs {
        posting,
        report,
        snapshots: &snapshots,
        kinds,
        company: company_without_excerpt.as_ref().or(company),
        started,
    };
    let produced = match generator {
        Generator::Algorithm => {
            let current;
            let prepared = if !kinds.iter().any(|kind| kind == "cover_letter") {
                sources::PreparedInput::NotConfigured
            } else {
                match &origin {
                    Origin::Evaluation {
                        prepared_paragraphs,
                        ..
                    } => sources::PreparedInput::from_snapshot(*prepared_paragraphs),
                    Origin::Direct { .. } => {
                        current = sources::prepared_paragraphs(config);
                        current.as_bytes()
                    }
                }
            };
            algorithm_attempt(config, &inputs, short_form, requested_language, prepared)
        }
        Generator::OpenCode => {
            opencode_attempt(config, &origin, &inputs, prefix, operation).await?
        }
    };
    #[cfg(test)]
    operation_tests::pause(config, operation_tests::Phase::OutputReady).await;
    let completed_without_cancellation = operation.begin_acceptance();
    #[cfg(test)]
    operation_tests::pause(config, operation_tests::Phase::Accepting).await;
    let cleanup = match produced.workspace {
        Some(workspace) => workspace
            .close()
            .map_err(|_| origin.error(Failure::WorkingDirectory)),
        None => Ok(()),
    };
    let mut attempt = produced.attempt?;
    if !completed_without_cancellation || produced.cancelled {
        attempt.reject("cancelled", "cancelled", origin.error(Failure::Cancelled));
    } else if let Some((lifecycle, outcome, error)) = produced.failure {
        attempt.reject(lifecycle, outcome, error);
    }
    if let Err(error) = cleanup {
        attempt.reject("failed", "cleanup_failed", error);
    }
    attempt.duration_ms = started.elapsed().as_millis() as i64;
    Ok(attempt)
}

/// The captured inputs both generators work from.
struct Inputs<'a> {
    posting: &'a str,
    report: Option<&'a serde_json::Value>,
    snapshots: &'a [(&'a str, &'a [u8])],
    kinds: &'a [String],
    /// Confirmed company details; both generators use them only in the cover
    /// letter.
    company: Option<&'a storage::CompanyContext>,
    started: std::time::Instant,
}

/// The diagnostic kind of a generation explanation. It lives only in that
/// generation's Run, like the company details it lists (ADR 0011).
pub(crate) const EXPLANATION_KIND: &str = "document_explanation";
/// Above this serialised size the CV evidence is cut to
/// `TRUNCATED_EVIDENCE` lines per requirement.
const EXPLANATION_LIMIT: usize = 256 * 1024;
const TRUNCATED_EVIDENCE: usize = 3;

/// What went into a generation (plan section 2.5): the confirmed company
/// details, the CV lines the cover letter quotes and the CV coverage per
/// requirement. OpenCode explanations carry neither letter nor CV evidence
/// because jobFinder cannot observe which CV lines OpenCode used.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Explanation<'a> {
    version: u8,
    generator: &'static str,
    company: Option<&'a storage::CompanyContext>,
    cover_letter: Option<documents::LetterEvidence>,
    cv: Option<documents::Coverage>,
    /// Some CV evidence was left out to keep the explanation small.
    truncated: bool,
}

/// Serialise the explanation, cutting the CV evidence when it exceeds `limit`.
fn explanation_content(mut explanation: Explanation<'_>, limit: usize) -> Option<Vec<u8>> {
    let content = serde_json::to_vec(&explanation).ok()?;
    if content.len() <= limit {
        return Some(content);
    }
    for requirement in explanation
        .cv
        .iter_mut()
        .flat_map(|cv| cv.requirements.iter_mut())
    {
        if requirement.evidence.len() > TRUNCATED_EVIDENCE {
            requirement.evidence.truncate(TRUNCATED_EVIDENCE);
            explanation.truncated = true;
        }
    }
    serde_json::to_vec(&explanation).ok()
}

/// Append the explanation as the last diagnostic, unless the Run could then
/// no longer be stored; the documents never depend on it.
fn record_explanation(
    diagnostics: &mut Vec<storage::DiagnosticInput>,
    explanation: Explanation<'_>,
) {
    let Some(content) = explanation_content(explanation, EXPLANATION_LIMIT) else {
        return;
    };
    let total = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.content.len())
        .sum::<usize>();
    if diagnostics.len() < storage::RUN_DIAGNOSTICS_MAX
        && content.len() <= storage::DIAGNOSTIC_BYTES_MAX
        && total.saturating_add(content.len()) <= storage::RUN_DIAGNOSTIC_BYTES_MAX
    {
        diagnostics.push(storage::DiagnosticInput {
            kind: EXPLANATION_KIND.into(),
            content,
        });
    }
}

/// The explanation an attempt recorded, as JSON.
pub(crate) fn explanation(attempt: &storage::GenerationAttempt) -> Option<serde_json::Value> {
    attempt
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.kind == EXPLANATION_KIND)
        .and_then(|diagnostic| serde_json::from_slice(&diagnostic.content).ok())
}

/// Compose on this device from the Primary CV. A composition error is a failed
/// generation, recorded like any other rejected attempt.
fn algorithm_attempt(
    config: &Config,
    inputs: &Inputs<'_>,
    short_form: bool,
    requested_language: Option<DocumentLanguage>,
    prepared: sources::PreparedInput<&[u8]>,
) -> Produced {
    let request = documents::Request {
        posting: inputs.posting,
        report: inputs.report,
        snapshots: inputs.snapshots,
        kinds: inputs.kinds,
        short_form,
        letter_date: chrono::Local::now().date_naive(),
        requested_language,
        company: inputs.company.and_then(|company| company.name.as_deref()),
        role: inputs.company.and_then(|company| company.role.as_deref()),
        focus: inputs.company.and_then(|company| company.focus.as_deref()),
        source: inputs.company.and_then(|company| company.source.as_deref()),
        source_url: inputs
            .company
            .and_then(|company| company.source_url.as_deref()),
    };
    let prompt_build_ms = inputs.started.elapsed().as_millis() as i64;
    let composition_started = std::time::Instant::now();
    let mut diagnostics = Vec::new();
    let saved_snapshots = inputs.report.map(|_| inputs.snapshots);
    let language = requested_language.unwrap_or_else(|| {
        suggested_language(
            config,
            documents::posting_language(inputs.posting),
            saved_snapshots,
        )
    });
    let output = (|| {
        let (path, bytes) = if let Some(snapshots) = saved_snapshots {
            with_alternative(
                language,
                frozen_primary_cv(config, snapshots, language),
                || frozen_primary_cv(config, snapshots, language.other()).is_ok(),
            )?
        } else {
            *inputs
                .snapshots
                .first()
                .ok_or_else(|| missing_cv(language, false))?
        };
        let legacy = config.uses_legacy_primary_cv() && language == English;
        match prepared {
            sources::PreparedInput::NotConfigured if legacy => documents::compose(&request),
            sources::PreparedInput::NotConfigured => {
                documents::compose_for_language(&request, path, bytes, language, false)
            }
            _ => {
                documents::compose_with_prepared(&request, path, bytes, language, legacy, prepared)
            }
        }
    })();
    let (documents, prompt, failure) = match output {
        Ok(output) => {
            let explanation = Explanation {
                version: 1,
                generator: Generator::Algorithm.id(),
                // Only the cover letter uses the company details.
                company: output.letter.as_ref().and(inputs.company),
                cover_letter: output.letter,
                cv: inputs
                    .kinds
                    .iter()
                    .any(|kind| kind == "cv")
                    .then_some(output.coverage),
                truncated: false,
            };
            record_explanation(&mut diagnostics, explanation);
            (output.documents, output.prompt, None)
        }
        Err(error) => (
            Vec::new(),
            documents::failure_prompt(&request, language),
            Some(("failed", error.code, error)),
        ),
    };
    Produced {
        attempt: Ok(storage::GenerationAttempt {
            result: Ok(documents),
            lifecycle: "completed",
            provider: documents::PROVIDER,
            endpoint: documents::ENDPOINT,
            prompt_version: documents::PROMPT_VERSION,
            contract_version: documents::CONTRACT_VERSION,
            prompt,
            model: documents::MODEL.into(),
            effort: documents::EFFORT.into(),
            diagnostics,
            duration_ms: 0,
            stage_timings: storage::StageTimings {
                prompt_build_ms,
                model_run_ms: composition_started.elapsed().as_millis() as i64,
                normalization_ms: 0,
                persistence_ms: 0, // Filled by the saved adapter; direct drafts never persist.
            },
        }),
        failure,
        cancelled: false,
        workspace: None,
    }
}

/// Materialize only captured bytes and execute the existing trusted process adapter.
async fn opencode_attempt(
    config: &Config,
    origin: &Origin<'_>,
    inputs: &Inputs<'_>,
    prefix: &str,
    operation: &Operation<'_>,
) -> Result<Produced, storage::StorageError> {
    let kinds = inputs.kinds;
    let workspace = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&config.working_directory)
        .map_err(|_| origin.error(Failure::WorkingDirectory))?;
    let mapping = materialize(workspace.path(), inputs.snapshots)?;
    let directory = workspace.path().to_string_lossy();
    // Only the cover letter uses the company details, so a CV-only request
    // neither sends nor lists them.
    let company = inputs
        .company
        .filter(|_| kinds.iter().any(|kind| kind == "cover_letter"));
    let prompt = match inputs.report {
        Some(report) => {
            opencode::documents_prompt(inputs.posting, report, &directory, &mapping, kinds, company)
        }
        None => {
            opencode::documents_prompt_direct(inputs.posting, &directory, &mapping, kinds, company)
        }
    };
    let identities = mapping.iter().map(|(source, _)| source.clone()).collect();
    let prompt_build_ms = inputs.started.elapsed().as_millis() as i64;
    let model_started = std::time::Instant::now();
    let run_result = opencode::run_trusted(
        config,
        &prompt,
        None,
        identities,
        Some(operation.cancellation()),
        |_| {},
    )
    .await;
    let model_run_ms = model_started.elapsed().as_millis() as i64;
    let Ok(output) = run_result else {
        return Ok(Produced {
            attempt: Err(origin.error(Failure::Request)),
            failure: None,
            cancelled: false,
            workspace: Some(workspace),
        });
    };
    let normalization_started = std::time::Instant::now();
    let valid = output.lifecycle == "completed"
        && output.documents.as_ref().is_some_and(|documents| {
            documents.len() == kinds.len()
                && documents
                    .iter()
                    .all(|document| kinds.contains(&document.kind))
        });
    let failure = if matches!(output.outcome, "unavailable" | "incompatible_version") {
        Some(("failed", output.outcome, origin.error(Failure::OpenCode)))
    } else if output.outcome == "provider_error" {
        Some(("failed", output.outcome, origin.error(Failure::Provider)))
    } else if !valid {
        let lifecycle = if output.lifecycle == "incomplete" {
            "incomplete"
        } else {
            "failed"
        };
        let outcome = if output.outcome == "completed" {
            "invalid_documents"
        } else {
            output.outcome
        };
        Some((lifecycle, outcome, origin.error(Failure::Output)))
    } else {
        None
    };
    let documents = output
        .documents
        .unwrap_or_default()
        .into_iter()
        .map(|document| storage::GeneratedDocumentInput {
            kind: document.kind,
            content: document.content,
        })
        .collect();
    let mut diagnostics = output
        .diagnostics
        .into_iter()
        .map(|diagnostic| storage::DiagnosticInput {
            kind: diagnostic.stream.into(),
            content: diagnostic.content,
        })
        .collect();
    // jobFinder cannot observe which CV lines OpenCode used; it lists the
    // company details the prompt carried.
    let explanation = Explanation {
        version: 1,
        generator: Generator::OpenCode.id(),
        company,
        cover_letter: None,
        cv: None,
        truncated: false,
    };
    record_explanation(&mut diagnostics, explanation);
    Ok(Produced {
        attempt: Ok(storage::GenerationAttempt {
            result: Ok(documents),
            lifecycle: "completed",
            provider: "opencode",
            endpoint: "unknown",
            prompt_version: opencode::DOCUMENTS_PROMPT_VERSION,
            contract_version: opencode::CONTRACT_VERSION,
            prompt,
            model: output.resolved_model.unwrap_or_else(|| "unresolved".into()),
            effort: output.effort.unwrap_or_else(|| "inherited".into()),
            diagnostics,
            duration_ms: 0,
            stage_timings: storage::StageTimings {
                prompt_build_ms,
                model_run_ms,
                normalization_ms: normalization_started.elapsed().as_millis() as i64,
                persistence_ms: 0, // Filled by the saved adapter; direct drafts never persist.
            },
        }),
        failure,
        cancelled: output.lifecycle == "cancelled",
        workspace: Some(workspace),
    })
}

fn materialize(
    frozen: &std::path::Path,
    snapshots: &[(&str, &[u8])],
) -> Result<Vec<(String, String)>, storage::StorageError> {
    let mut mapping = Vec::with_capacity(snapshots.len());
    for (position, (source, content)) in snapshots.iter().enumerate() {
        let relative = format!("snapshot-{position}.bin");
        std::fs::write(frozen.join(&relative), content).map_err(|_| storage::StorageError {
            code: "unavailable",
            message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
        })?;
        mapping.push(((*source).to_owned(), relative));
    }
    Ok(mapping)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::{Coverage, CoverageEvidence, CoverageRequirement};

    fn with_evidence(lines: usize) -> Explanation<'static> {
        Explanation {
            version: 1,
            generator: Generator::Algorithm.id(),
            company: None,
            cover_letter: None,
            cv: Some(Coverage {
                requirements: vec![CoverageRequirement {
                    title: "Rust".into(),
                    weight: 10,
                    status: "direct".into(),
                    eligible: true,
                    evidence: (0..lines)
                        .map(|line| CoverageEvidence {
                            job: None,
                            text: format!("Line {line}"),
                        })
                        .collect(),
                }],
            }),
            truncated: false,
        }
    }

    fn parsed(content: Option<Vec<u8>>) -> serde_json::Value {
        serde_json::from_slice(&content.unwrap()).unwrap()
    }

    fn evidence(explanation: &serde_json::Value) -> usize {
        explanation["cv"]["requirements"][0]["evidence"]
            .as_array()
            .unwrap()
            .len()
    }

    #[test]
    fn large_explanations_keep_three_evidence_lines_per_requirement() {
        let small = parsed(explanation_content(with_evidence(5), EXPLANATION_LIMIT));
        assert_eq!(small["truncated"], false);
        assert_eq!(evidence(&small), 5);
        let cut = parsed(explanation_content(with_evidence(5), 64));
        assert_eq!(cut["truncated"], true);
        assert_eq!(evidence(&cut), 3);
        assert_eq!(
            cut["cv"]["requirements"][0]["evidence"][2]["text"],
            "Line 2"
        );
        // Nothing was left out, so the explanation is complete.
        let few = parsed(explanation_content(with_evidence(3), 64));
        assert_eq!(few["truncated"], false);
        assert_eq!(evidence(&few), 3);
    }

    #[test]
    fn the_explanation_never_makes_a_run_unstorable() {
        let stdout = |content: Vec<u8>| storage::DiagnosticInput {
            kind: "stdout".into(),
            content,
        };
        let mut diagnostics = vec![stdout(Vec::new()); storage::RUN_DIAGNOSTICS_MAX - 1];
        record_explanation(&mut diagnostics, with_evidence(1));
        assert_eq!(diagnostics.len(), storage::RUN_DIAGNOSTICS_MAX);
        assert_eq!(diagnostics.last().unwrap().kind, EXPLANATION_KIND);
        record_explanation(&mut diagnostics, with_evidence(1));
        assert_eq!(diagnostics.len(), storage::RUN_DIAGNOSTICS_MAX);
        let mut full = vec![stdout(vec![0; storage::RUN_DIAGNOSTIC_BYTES_MAX])];
        record_explanation(&mut full, with_evidence(1));
        assert_eq!(full.len(), 1);
    }
}
