//! Frozen document execution for saved Evaluations and ephemeral direct drafts.
//! Callers own input capture/storage and retain their operation guard through persistence.
#[cfg(test)]
use crate::operation_tests;
use crate::{active_operation::Operation, opencode, setup::Config, sources, storage};

pub(crate) enum Origin<'a> {
    Evaluation {
        posting: &'a str,
        report: &'a serde_json::Value,
        snapshots: &'a [storage::Snapshot],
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

pub(crate) async fn check_readiness() -> Result<(), storage::StorageError> {
    let diagnostic = opencode::diagnostic().await;
    if diagnostic.status != "ready" {
        return Err(storage::StorageError {
            code: "opencode_unavailable",
            message: diagnostic.message,
        });
    }
    Ok(())
}

/// Materialize only captured bytes, execute the existing trusted process adapter,
/// settle cancellation and cleanup, then return exactly the requested documents.
pub(crate) async fn execute(
    config: &Config,
    origin: Origin<'_>,
    kinds: &[String],
    operation: &Operation<'_>,
) -> Result<storage::GenerationAttempt, storage::StorageError> {
    let started = std::time::Instant::now();
    let (posting, report, snapshots, prefix): (_, _, Vec<(&str, &[u8])>, _) = match &origin {
        Origin::Evaluation {
            posting,
            report,
            snapshots,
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
    let temporary = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&config.working_directory)
        .map_err(|_| origin.error(Failure::WorkingDirectory))?;
    let mapping = materialize(temporary.path(), &snapshots)?;
    let directory = temporary.path().to_string_lossy();
    let prompt = match report {
        Some(report) => opencode::documents_prompt(posting, report, &directory, &mapping, kinds),
        None => opencode::documents_prompt_direct(posting, &directory, &mapping, kinds),
    };
    let identities = mapping.iter().map(|(source, _)| source.clone()).collect();
    let prompt_build_ms = started.elapsed().as_millis() as i64;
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
    #[cfg(test)]
    operation_tests::pause(config, operation_tests::Phase::OutputReady).await;
    let completed_without_cancellation = operation.begin_acceptance();
    #[cfg(test)]
    operation_tests::pause(config, operation_tests::Phase::Accepting).await;
    let cleanup = temporary
        .close()
        .map_err(|_| origin.error(Failure::WorkingDirectory));
    // Adapter request rejection occurs before execution, so it fabricates no Run.
    let output = run_result.map_err(|_| origin.error(Failure::Request))?;
    let normalization_started = std::time::Instant::now();
    let valid = output.lifecycle == "completed"
        && output.documents.as_ref().is_some_and(|documents| {
            documents.len() == kinds.len()
                && documents
                    .iter()
                    .all(|document| kinds.contains(&document.kind))
        });
    let documents = output
        .documents
        .unwrap_or_default()
        .into_iter()
        .map(|document| storage::GeneratedDocumentInput {
            kind: document.kind,
            content: document.content,
        })
        .collect();
    let mut attempt = storage::GenerationAttempt {
        result: Ok(documents),
        lifecycle: "completed",
        provider: "opencode",
        endpoint: "unknown",
        prompt_version: opencode::DOCUMENTS_PROMPT_VERSION,
        contract_version: opencode::CONTRACT_VERSION,
        prompt,
        model: output.resolved_model.unwrap_or_else(|| "unresolved".into()),
        effort: output.effort.unwrap_or_else(|| "inherited".into()),
        diagnostics: output
            .diagnostics
            .into_iter()
            .map(|diagnostic| storage::DiagnosticInput {
                kind: diagnostic.stream.into(),
                content: diagnostic.content,
            })
            .collect(),
        duration_ms: 0,
        stage_timings: storage::StageTimings {
            prompt_build_ms,
            model_run_ms,
            normalization_ms: 0,
            persistence_ms: 0, // Filled by the saved adapter; direct drafts never persist.
        },
    };
    if !completed_without_cancellation || output.lifecycle == "cancelled" {
        attempt.reject("cancelled", "cancelled", origin.error(Failure::Cancelled));
    } else if matches!(output.outcome, "unavailable" | "incompatible_version") {
        attempt.reject("failed", output.outcome, origin.error(Failure::OpenCode));
    } else if output.outcome == "provider_error" {
        attempt.reject("failed", output.outcome, origin.error(Failure::Provider));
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
        attempt.reject(lifecycle, outcome, origin.error(Failure::Output));
    }
    if let Err(error) = cleanup {
        attempt.reject("failed", "cleanup_failed", error);
    }
    attempt.duration_ms = started.elapsed().as_millis() as i64;
    attempt.stage_timings.normalization_ms = normalization_started.elapsed().as_millis() as i64;
    Ok(attempt)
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
