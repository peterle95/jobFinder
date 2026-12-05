//! Frozen document execution for saved Evaluations and ephemeral direct drafts.
//! Callers own input capture/storage and retain their operation guard through persistence.
#[cfg(test)]
use crate::operation_tests;
use crate::{
    active_operation::Operation,
    documents,
    documents::DocumentLanguage,
    opencode,
    setup::{self, Config},
    sources, storage,
};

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

/// A Document Generator: the component that writes a CV or cover letter
/// (ADR 0011). This `impl` and the two adapters, `algorithm_attempt` and
/// `opencode_attempt`, are the only code that tells the generators apart.
/// Commands, storage and the UI read a generator's `capabilities` and
/// `identity` instead, and one generator never falls back to the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Generator {
    /// The built-in algorithm in `documents.rs`; it runs on this device.
    Algorithm,
    /// The external OpenCode agent with its own provider configuration.
    OpenCode,
}

/// What a generator accepts and needs. The UI offers a control only when the
/// generator takes it, and `Generator::configure` rejects the rest.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Capabilities {
    /// Writes in a requested Document Language.
    pub(crate) document_language: bool,
    /// Writes a short-form CV.
    pub(crate) short_form: bool,
    /// Uses the Prepared Paragraphs in the cover letter.
    pub(crate) prepared_paragraphs: bool,
    /// Runs only while OpenCode is ready.
    pub(crate) requires_opencode: bool,
    /// A direct draft reads the sources the user selects rather than the
    /// Primary CV set in Settings.
    pub(crate) reads_selected_sources: bool,
    /// Its explanation lists the CV lines behind each requirement.
    pub(crate) explains_cv_evidence: bool,
}

/// How a generator's Runs record what wrote them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Identity {
    pub(crate) provider: &'static str,
    pub(crate) endpoint: &'static str,
    pub(crate) prompt_version: &'static str,
    pub(crate) contract_version: &'static str,
    /// Recorded unless the generator reports the model it used.
    pub(crate) model: &'static str,
    /// Recorded unless the generator reports its effort.
    pub(crate) effort: &'static str,
}

/// A generator with the options it accepted for one request.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Configured {
    generator: Generator,
    short_form: bool,
    language: Option<DocumentLanguage>,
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

    pub(crate) fn capabilities(self) -> Capabilities {
        match self {
            Self::Algorithm => Capabilities {
                document_language: true,
                short_form: true,
                prepared_paragraphs: true,
                requires_opencode: false,
                reads_selected_sources: false,
                explains_cv_evidence: true,
            },
            Self::OpenCode => Capabilities {
                document_language: false,
                short_form: false,
                prepared_paragraphs: false,
                requires_opencode: true,
                reads_selected_sources: true,
                explains_cv_evidence: false,
            },
        }
    }

    pub(crate) fn identity(self) -> Identity {
        match self {
            Self::Algorithm => Identity {
                provider: documents::PROVIDER,
                endpoint: documents::ENDPOINT,
                prompt_version: documents::PROMPT_VERSION,
                contract_version: documents::CONTRACT_VERSION,
                model: documents::MODEL,
                effort: documents::EFFORT,
            },
            Self::OpenCode => Identity {
                provider: "opencode",
                endpoint: "unknown",
                prompt_version: opencode::DOCUMENTS_PROMPT_VERSION,
                contract_version: opencode::CONTRACT_VERSION,
                model: "unresolved",
                effort: "inherited",
            },
        }
    }

    /// Accept the request options this generator takes. Asking for one it does
    /// not take is the fixed `invalid` request error.
    pub(crate) fn configure(
        self,
        short_form: bool,
        language: Option<DocumentLanguage>,
    ) -> Result<Configured, storage::StorageError> {
        let capabilities = self.capabilities();
        if (short_form && !capabilities.short_form)
            || (language.is_some() && !capabilities.document_language)
        {
            return Err(storage::invalid_request());
        }
        Ok(Configured {
            generator: self,
            short_form,
            language,
        })
    }

    /// Capture the selected sources for a direct draft, when this generator
    /// reads them; otherwise it reads the Primary CV set in Settings itself.
    pub(crate) fn direct_snapshots(
        self,
        config: &Config,
        paths: Vec<String>,
    ) -> Result<Vec<sources::SourceSnapshot>, storage::StorageError> {
        if !self.capabilities().reads_selected_sources {
            return Ok(Vec::new());
        }
        let paths: Vec<_> = paths.into_iter().map(std::path::PathBuf::from).collect();
        sources::snapshot(config, &paths).map_err(|error| storage::StorageError {
            code: error.code,
            message: "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no documents were generated.",
        })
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
        if !self.capabilities().requires_opencode {
            return Ok(());
        }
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

/// The generators the UI offers, with what each takes and needs.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalogue {
    default_generator: &'static str,
    generators: Vec<GeneratorInfo>,
}

#[derive(serde::Serialize)]
struct GeneratorInfo {
    id: &'static str,
    /// The provider its Runs record, so a Run can be traced to its generator.
    provider: &'static str,
    capabilities: Capabilities,
}

pub(crate) fn catalogue() -> Catalogue {
    Catalogue {
        default_generator: setup::DEFAULT_DOCUMENT_GENERATOR,
        generators: Generator::ALL
            .into_iter()
            .map(|generator| GeneratorInfo {
                id: generator.id(),
                provider: generator.identity().provider,
                capabilities: generator.capabilities(),
            })
            .collect(),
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

/// Run the configured generator on captured inputs, settle cancellation and
/// cleanup, then return exactly the requested documents.
pub(crate) async fn execute(
    config: &Config,
    configured: Configured,
    origin: Origin<'_>,
    kinds: &[String],
    company: Option<&storage::CompanyContext>,
    operation: &Operation<'_>,
) -> Result<storage::GenerationAttempt, storage::StorageError> {
    let started = std::time::Instant::now();
    let (posting, report, snapshots): (_, _, Vec<(&str, &[u8])>) = match &origin {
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
        ),
        Origin::Direct { posting, snapshots } => (
            *posting,
            None,
            snapshots
                .iter()
                .map(|s| (s.source_path.as_str(), s.content.as_slice()))
                .collect(),
        ),
    };
    let inputs = Inputs {
        posting,
        report,
        snapshots: &snapshots,
        kinds,
        company,
        started,
    };
    let produced = match configured.generator {
        Generator::Algorithm => algorithm_attempt(
            config,
            &origin,
            &inputs,
            configured.short_form,
            configured.language,
        ),
        Generator::OpenCode => opencode_attempt(config, &origin, &inputs, operation).await?,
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
    origin: &Origin<'_>,
    inputs: &Inputs<'_>,
    short_form: bool,
    requested_language: Option<DocumentLanguage>,
) -> Produced {
    let current;
    let prepared = if !inputs.kinds.iter().any(|kind| kind == "cover_letter") {
        sources::PreparedInput::NotConfigured
    } else {
        match origin {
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
    // A saved Evaluation reads its frozen snapshots; a direct draft reads the
    // Primary CV set in Settings now.
    let primary_cv = match origin {
        Origin::Evaluation { .. } => documents::CvSource::Frozen(inputs.snapshots),
        Origin::Direct { .. } => documents::CvSource::Current,
    };
    let request = documents::Request {
        posting: inputs.posting,
        report: inputs.report,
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
    let resolution = documents::resolve(config, inputs.posting, requested_language, primary_cv);
    let language = resolution.language;
    let output = resolution
        .primary_cv
        .and_then(|primary_cv| documents::compose(&request, language, &primary_cv, prepared));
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
    let identity = Generator::Algorithm.identity();
    Produced {
        attempt: Ok(storage::GenerationAttempt {
            result: Ok(documents),
            lifecycle: "completed",
            provider: identity.provider,
            endpoint: identity.endpoint,
            prompt_version: identity.prompt_version,
            contract_version: identity.contract_version,
            prompt,
            model: identity.model.into(),
            effort: identity.effort.into(),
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
    operation: &Operation<'_>,
) -> Result<Produced, storage::StorageError> {
    let kinds = inputs.kinds;
    let prefix = match origin {
        Origin::Evaluation { .. } => "jobfinder-frozen-documents-",
        Origin::Direct { .. } => "jobfinder-direct-documents-",
    };
    let workspace = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&config.working_directory)
        .map_err(|_| origin.error(Failure::WorkingDirectory))?;
    let mapping = materialize(workspace.path(), inputs.snapshots)?;
    let directory = workspace.path().to_string_lossy();
    // The opt-in posting excerpt belongs to the built-in German letter only.
    let company_without_excerpt = inputs
        .company
        .filter(|company| company.source.as_deref() == Some(crate::company::GERMAN_EXCERPT_SOURCE))
        .map(|company| storage::CompanyContext {
            name: company.name.clone(),
            role: company.role.clone(),
            focus: None,
            source: None,
            source_url: None,
        });
    // Only the cover letter uses the company details, so a CV-only request
    // neither sends nor lists them.
    let company = company_without_excerpt
        .as_ref()
        .or(inputs.company)
        .filter(|_| kinds.iter().any(|kind| kind == "cover_letter"));
    let prompt = opencode::documents_prompt(
        inputs.posting,
        inputs.report,
        &directory,
        &mapping,
        kinds,
        company,
    );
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
    let identity = Generator::OpenCode.identity();
    Ok(Produced {
        attempt: Ok(storage::GenerationAttempt {
            result: Ok(documents),
            lifecycle: "completed",
            provider: identity.provider,
            endpoint: identity.endpoint,
            prompt_version: identity.prompt_version,
            contract_version: identity.contract_version,
            prompt,
            model: output
                .resolved_model
                .unwrap_or_else(|| identity.model.into()),
            effort: output.effort.unwrap_or_else(|| identity.effort.into()),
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

    fn config(repository: &tempfile::TempDir) -> Config {
        serde_json::from_value(serde_json::json!({
            "repository": setup::display_path(&repository.path().canonicalize().unwrap()),
            "workingDirectory": "",
            "dbHost": "", "dbPort": 0, "dbName": "", "dbUser": "",
        }))
        .unwrap()
    }

    fn code<T>(result: Result<T, storage::StorageError>) -> Option<&'static str> {
        result.err().map(|error| error.code)
    }

    #[test]
    fn the_built_in_generator_takes_the_language_short_form_and_prepared_paragraphs() {
        let capabilities = Generator::Algorithm.capabilities();
        assert!(capabilities.document_language);
        assert!(capabilities.short_form);
        assert!(capabilities.prepared_paragraphs);
        assert!(capabilities.explains_cv_evidence);
        assert!(!capabilities.requires_opencode);
        assert!(!capabilities.reads_selected_sources);
    }

    #[test]
    fn opencode_needs_opencode_and_reads_the_selected_sources() {
        let capabilities = Generator::OpenCode.capabilities();
        assert!(capabilities.requires_opencode);
        assert!(capabilities.reads_selected_sources);
        assert!(!capabilities.document_language);
        assert!(!capabilities.short_form);
        assert!(!capabilities.prepared_paragraphs);
        assert!(!capabilities.explains_cv_evidence);
    }

    #[test]
    fn each_generator_names_itself_in_its_runs() {
        let algorithm = Generator::Algorithm.identity();
        assert_eq!(
            (
                algorithm.provider,
                algorithm.endpoint,
                algorithm.prompt_version,
                algorithm.contract_version,
                algorithm.model,
                algorithm.effort,
            ),
            (
                "local",
                "local",
                "documents.algorithm.v4",
                "jobfinder.run.v1",
                "jobfinder.algorithm",
                "deterministic",
            )
        );
        let opencode = Generator::OpenCode.identity();
        assert_eq!(
            (
                opencode.provider,
                opencode.endpoint,
                opencode.prompt_version,
                opencode.contract_version,
                opencode.model,
                opencode.effort,
            ),
            (
                "opencode",
                "unknown",
                "documents.v3",
                "jobfinder.run.v1",
                "unresolved",
                "inherited",
            )
        );
    }

    #[test]
    fn a_generator_rejects_options_it_does_not_take() {
        assert_eq!(
            code(Generator::OpenCode.configure(true, None)),
            Some("invalid")
        );
        assert_eq!(
            code(Generator::OpenCode.configure(false, Some(DocumentLanguage::German))),
            Some("invalid")
        );
        assert_eq!(code(Generator::OpenCode.configure(false, None)), None);
        assert_eq!(
            code(Generator::Algorithm.configure(true, Some(DocumentLanguage::German))),
            None
        );
    }

    #[test]
    fn only_a_generator_that_reads_selected_sources_captures_them() {
        let repository = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let path = outside.path().join("cv.md");
        std::fs::write(&path, "CV").unwrap();
        let paths = vec![path.to_string_lossy().into_owned()];
        let config = config(&repository);
        assert!(Generator::Algorithm
            .direct_snapshots(&config, paths.clone())
            .unwrap()
            .is_empty());
        let rejected = Generator::OpenCode
            .direct_snapshots(&config, paths)
            .err()
            .unwrap();
        assert_eq!(rejected.message, "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no documents were generated.");
        let inside = repository.path().join("cv.md");
        std::fs::write(&inside, "CV").unwrap();
        let captured = Generator::OpenCode
            .direct_snapshots(&config, vec![inside.to_string_lossy().into_owned()])
            .unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].content, b"CV");
    }

    #[test]
    fn the_catalogue_offers_every_generator_with_what_it_takes() {
        assert_eq!(
            serde_json::to_value(catalogue()).unwrap(),
            serde_json::json!({
                "defaultGenerator": "algorithm",
                "generators": [
                    {
                        "id": "algorithm",
                        "provider": "local",
                        "capabilities": {
                            "documentLanguage": true,
                            "shortForm": true,
                            "preparedParagraphs": true,
                            "requiresOpencode": false,
                            "readsSelectedSources": false,
                            "explainsCvEvidence": true,
                        },
                    },
                    {
                        "id": "opencode",
                        "provider": "opencode",
                        "capabilities": {
                            "documentLanguage": false,
                            "shortForm": false,
                            "preparedParagraphs": false,
                            "requiresOpencode": true,
                            "readsSelectedSources": true,
                            "explainsCvEvidence": false,
                        },
                    },
                ],
            })
        );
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
