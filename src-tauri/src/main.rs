#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod evaluation;
mod cv;
mod algorithm;
mod jev;
mod opencode;
mod setup;
mod secrets;
mod sources;
mod storage;
mod command_store;
#[cfg(test)]
mod session_tests;

use command_store::{CommandStore, Session};
use setup::{Config, Diagnostic, Loaded, Store};
use std::sync::Mutex;
use tauri::ipc::Channel;
use tauri::Manager;
use tokio::sync::watch;

#[derive(Default)]
struct ActiveRuns(Mutex<Option<ActiveRun>>);

struct ActiveRun {
    sender: watch::Sender<bool>,
    cancelled: bool,
}

fn finalize_output(
    output: opencode::RunOutput,
    completed_without_cancellation: bool,
) -> opencode::RunOutput {
    if completed_without_cancellation {
        output
    } else {
        let mut cancelled = jev::output("cancelled");
        cancelled.diagnostics = output.diagnostics;
        cancelled
    }
}

impl ActiveRuns {
    fn begin(&self) -> Result<watch::Receiver<bool>, storage::StorageError> {
        let mut active = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.is_some() {
            return Err(storage::StorageError {
                code: "conflict",
                message: "Another Evaluation Run is already active. Cancel it or wait for its terminal outcome before starting another.",
            });
        }
        let (sender, receiver) = watch::channel(false);
        *active = Some(ActiveRun {
            sender,
            cancelled: false,
        });
        Ok(receiver)
    }

    fn cancel(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .is_some_and(|active| {
                active.cancelled = true;
                active.sender.send_replace(true);
                true
            })
    }

    fn complete(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
            .is_some_and(|active| !active.cancelled)
    }

    fn finish(&self) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
    }
}

#[tauri::command]
fn load_config(store: tauri::State<'_, Store>) -> Loaded {
    store.load()
}

#[tauri::command]
fn save_config(config: Config, store: tauri::State<'_, Store>) -> Diagnostic {
    store.save(&config)
}

#[tauri::command]
fn save_jev_key(key: String) -> Diagnostic {
    if key.trim().is_empty() || key.encode_utf16().count() > 1280 || key.chars().any(char::is_control) {
        return Diagnostic { id: "jev", status: "invalid", message: "Enter a nonempty Jev API key without control characters (at most 1280 UTF-16 units, the Windows credential limit)." };
    }
    match secrets::set(secrets::JEV, &key) {
        Ok(()) => Diagnostic { id: "jev", status: "ready", message: "Jev key saved in the OS credential manager." },
        Err(()) => Diagnostic { id: "jev", status: "unavailable", message: "Unlock the OS credential manager and retry. The key was not saved to disk." },
    }
}

#[tauri::command]
async fn provision_database(user: String, password: String, store: tauri::State<'_, Store>, session: tauri::State<'_, Session>) -> Result<Diagnostic, ()> {
    let Some(config) = store.load().config else {
        return Ok(Diagnostic { id: "postgres", status: "missing", message: "Save the repository and career-material paths before provisioning PostgreSQL." });
    };
    let result = setup::provision(&config, &user, &password).await;
    if result.status == "ready" { session.discard(); }
    Ok(result)
}

#[tauri::command]
async fn run_diagnostics(store: tauri::State<'_, Store>, session: tauri::State<'_, Session>) -> Result<Vec<Diagnostic>, ()> {
    let loaded = store.load();
    let (opencode, postgres, migrations, jev) = tokio::join!(
        opencode::diagnostic(),
        setup::postgres(loaded.config.as_ref()),
        async {
            let migrations = setup::migrations(loaded.config.as_ref()).await;
            // Discard at the connection check, not after a potentially slow Jev check.
            if migrations.status == "ready" { session.discard(); }
            migrations
        },
        jev::diagnostic()
    );
    Ok(vec![loaded.diagnostic, opencode, postgres, migrations, jev])
}

#[tauri::command]
async fn run_opencode(
    request: opencode::RunRequest,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
) -> Result<opencode::RunOutput, opencode::AdapterError> {
    let config = store.load().config.ok_or(opencode::AdapterError {
        code: "configuration",
        message: "Save valid local settings before starting an OpenCode Run.",
    })?;
    opencode::run(&config, request, |event| {
        let _ = on_event.send(event);
    })
    .await
}

#[tauri::command]
fn snapshot_sources(
    paths: Vec<String>,
    store: tauri::State<'_, Store>,
) -> Result<Vec<sources::SourceSnapshot>, sources::SourceError> {
    let config = store.load().config.ok_or(sources::SourceError {
        code: "configuration",
        message: "Save a valid source boundary before creating snapshots.",
    })?;
    sources::snapshot(
        &config,
        &paths
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>(),
    )
}

async fn configured_pool(store: &Store, session: &Session) -> Result<sqlx::PgPool, storage::StorageError> {
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before using Evaluation storage.",
    })?;
    let pool = storage::connect(&config).await?;
    session.discard();
    Ok(pool)
}

#[tauri::command]
async fn remember_qualification(
    statement: String,
    verdict: storage::QualificationVerdict,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<storage::RememberedQualification, storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result = storage::remember_qualification(&pool, &statement, verdict).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn list_remembered_qualifications(store: tauri::State<'_, Store>, session: tauri::State<'_, Session>) -> Result<Vec<storage::RememberedQualification>, storage::StorageError> {
    if store.load().config.is_none() { return Ok(vec![]); }
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.remembered().await;
    backend.close().await;
    result
}

#[tauri::command]
async fn delete_remembered_qualification(statement: String, store: tauri::State<'_, Store>, session: tauri::State<'_, Session>) -> Result<(), storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result = storage::delete_remembered_qualification(&pool, &statement).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn create_evaluation(
    posting: String,
    paths: Vec<String>,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    storage::validate_submission(&posting, paths.len())?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid source boundary before creating an Evaluation.",
    })?;
    let snapshots = sources::snapshot(
        &config,
        &paths
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>(),
    )
    .map_err(|error| storage::StorageError {
        code: error.code,
        message: "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no Evaluation was stored.",
    })?;
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.create(
        storage::CreateEvaluationRequest {
            posting,
            snapshots: snapshots.into_iter().map(Into::into).collect(),
        },
    )
    .await;
    backend.close().await;
    result
}

#[tauri::command]
async fn persist_run(
    request: storage::PersistRunRequest,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Run, storage::StorageError> {
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.append(request, None).await;
    backend.close().await;
    result
}

fn frozen_snapshot_mapping(
    frozen: &std::path::Path,
    snapshots: &[storage::Snapshot],
) -> Result<Vec<(String, String)>, storage::StorageError> {
    let mut mapping = Vec::with_capacity(snapshots.len());
    for (position, snapshot) in snapshots.iter().enumerate() {
        let relative = format!("snapshot-{position}.bin");
        std::fs::write(frozen.join(&relative), &snapshot.content).map_err(|_| {
            storage::StorageError {
                code: "unavailable",
                message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
            }
        })?;
        mapping.push((snapshot.source_path.clone(), relative));
    }
    Ok(mapping)
}

fn validate_timeout(timeout_ms: Option<u64>) -> Result<(), storage::StorageError> {
    if timeout_ms == Some(0) {
        return Err(storage::StorageError {
            code: "invalid",
            message: "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying.",
        });
    }
    Ok(())
}

async fn execute_evaluation(
    backend: &CommandStore<'_>,
    _config: &Config,
    evaluation: storage::Evaluation,
    prior_run_id: Option<String>,
    timeout_ms: Option<u64>,
    on_event: Channel<opencode::RunEvent>,
    cancellation: watch::Receiver<bool>,
    active_runs: &ActiveRuns,
) -> Result<storage::Evaluation, storage::StorageError> {
    let prompt = format!("{}: cv-relevance.v2 English/German local filter first (up to 2048 segments, exclude duties, context and duplicates); classify up to 64 posting segments; match and score only must_have/nice_to_have classifications with weights 3/1; semantic-matching.v1: compare top-6 of up to 100 frozen text chunks and top-6 saved corrections by meaning; host evidence, confidence >= 0.70 (partial >= 0.50, semantic correction >= 0.85); confirmations/exact corrections take precedence. Selected snapshots: {}.", evaluation::PROMPT_VERSION, evaluation.snapshots.len());
    let identities = evaluation
        .snapshots
        .iter()
        .map(|snapshot| snapshot.source_path.clone())
        .collect::<Vec<_>>();
    let result = async {
        let remembered = match backend.remembered().await {
            Ok(qualifications) => qualifications.into_iter().map(|q| (q.normalized_statement, q.verdict)).collect(),
            Err(error) => {
                active_runs.finish();
                return Err(error);
            }
        };
        let output = jev::evaluate(
            &evaluation.posting,
            &evaluation.snapshots,
            &remembered,
            timeout_ms,
            cancellation,
            |event| {
                if !matches!(&event.detail, opencode::RunEventDetail::Finished { .. }) {
                    let _ = on_event.send(event);
                }
            },
        )
        .await;
        // This atomic handoff makes cancellation and acceptance mutually
        // exclusive: once acceptance begins, the Run is no longer cancellable.
        let completed_without_cancellation = active_runs.complete();
        let mut output = finalize_output(output, completed_without_cancellation);
        let mut run_lifecycle = output.lifecycle.to_string();
        let mut evaluation_lifecycle = match run_lifecycle.as_str() {
            "completed" => "accepted",
            "failed" => "failed",
            "cancelled" => "cancelled",
            _ => "incomplete",
        };
        let report = if run_lifecycle == "completed" {
            output
                .report
                .as_ref()
                .and_then(|value| evaluation::normalize_accepted_report(value, &identities))
        } else {
            None
        };
        if evaluation_lifecycle == "accepted" && report.is_none() {
            run_lifecycle = "failed".into();
            evaluation_lifecycle = "failed";
            output.lifecycle = "failed";
            output.outcome = "rejected_output";
            output.report = None;
        } else {
            output.report = report.clone();
        }
        let _ = on_event.send(opencode::finished_event(&output));
        backend.append(
            storage::PersistRunRequest {
                evaluation_id: evaluation.id.clone(),
                prior_run_id,
                prompt,
                prompt_version: evaluation::PROMPT_VERSION.into(),
                contract_version: evaluation::CONTRACT_VERSION.into(),
                model: output.resolved_model.unwrap_or("unresolved".into()),
                effort: output.effort.unwrap_or("unresolved".into()),
                lifecycle: run_lifecycle,
                diagnostics: output
                    .diagnostics
                    .into_iter()
                    .map(|diagnostic| storage::DiagnosticInput {
                        kind: diagnostic.stream.to_string(),
                        content: diagnostic.content,
                    })
                    .collect(),
            },
            Some((evaluation_lifecycle, report)),
        )
        .await?;
        backend.load(&evaluation.id).await
    }
    .await;
    result
}

// Preserve the Evaluation desk's snake_case IPC arguments explicitly.
#[tauri::command(rename_all = "snake_case")]
async fn start_evaluation(
    posting: String,
    paths: Vec<String>,
    timeout_ms: Option<u64>,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
    active_runs: tauri::State<'_, ActiveRuns>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    storage::validate_submission(&posting, paths.len())?;
    validate_timeout(timeout_ms)?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid source boundary before starting an Evaluation.",
    })?;
    let cancellation = active_runs.begin()?;
    let snapshots = match sources::snapshot(
        &config,
        &paths
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>(),
    ) {
        Ok(snapshots) => snapshots,
        Err(error) => {
            active_runs.finish();
            return Err(storage::StorageError {
                code: error.code,
                message: "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no Evaluation was stored.",
            });
        }
    };
    let backend = match CommandStore::resolve(&store, &session).await {
        Ok(backend) => backend,
        Err(error) => {
            active_runs.finish();
            return Err(error);
        }
    };
    let created = backend.create(
        storage::CreateEvaluationRequest {
            posting: posting.clone(),
            snapshots: snapshots.into_iter().map(Into::into).collect(),
        },
    )
    .await;
    let evaluation = match created {
        Ok(evaluation) => evaluation,
        Err(error) => {
            backend.close().await;
            active_runs.finish();
            return Err(error);
        }
    };
    let loaded = execute_evaluation(
        &backend,
        &config,
        evaluation,
        None,
        timeout_ms,
        on_event,
        cancellation,
        &active_runs,
    )
    .await;
    backend.close().await;
    loaded
}

#[tauri::command]
fn cancel_active_evaluation(
    active_runs: tauri::State<'_, ActiveRuns>,
) -> Result<(), storage::StorageError> {
    if active_runs.cancel() {
        Ok(())
    } else {
        Err(storage::StorageError {
            code: "not_found",
            message: "No active Evaluation Run is available to cancel.",
        })
    }
}

#[tauri::command(rename_all = "snake_case")]
async fn retry_evaluation(
    evaluation_id: String,
    prior_run_id: String,
    timeout_ms: Option<u64>,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
    active_runs: tauri::State<'_, ActiveRuns>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    validate_timeout(timeout_ms)?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before retrying an Evaluation.",
    })?;
    let cancellation = active_runs.begin()?;
    let backend = match CommandStore::resolve(&store, &session).await {
        Ok(backend) => backend,
        Err(error) => {
            active_runs.finish();
            return Err(error);
        }
    };
    let evaluation = match backend.load(&evaluation_id).await {
        Ok(evaluation) => evaluation,
        Err(error) => {
            backend.close().await;
            active_runs.finish();
            return Err(error);
        }
    };
    if !evaluation.runs.iter().any(|run| run.id == prior_run_id) {
        backend.close().await;
        active_runs.finish();
        return Err(storage::StorageError {
            code: "conflict",
            message: "The prior Run does not belong to this Evaluation. Reload the Evaluation and retry with one of its Runs.",
        });
    }
    let result = execute_evaluation(
        &backend,
        &config,
        evaluation,
        Some(prior_run_id),
        timeout_ms,
        on_event,
        cancellation,
        &active_runs,
    )
    .await;
    backend.close().await;
    result
}

#[tauri::command(rename_all = "snake_case")]
async fn recalculate_evaluation(
    evaluation_id: String,
    prior_run_id: String,
    confirmations: Vec<evaluation::Confirmation>,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.recalculate(&evaluation_id, &prior_run_id, &confirmations).await;
    backend.close().await;
    result
}

#[tauri::command]
async fn cv_workspace(
    request: cv::Request,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<cv::Response, storage::StorageError> {
    let config = store.load().config.ok_or(storage::StorageError { code: "configuration", message: "Save valid settings before using CV facts." })?;
    let pool = configured_pool(&store, &session).await?;
    let result = cv::handle(&pool, &config, request).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn application_content_library(request: algorithm::LibraryRequest, store: tauri::State<'_, Store>, session: tauri::State<'_, Session>) -> Result<algorithm::SavedLibrary, storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result = algorithm::library(&pool, request).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn preview_content_selection(evaluation_id: String, selection: algorithm::Selection, store: tauri::State<'_, Store>, session: tauri::State<'_, Session>) -> Result<algorithm::Preview, storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result = algorithm::preview(&pool, &evaluation_id, &selection).await.map(|(_, _, preview, _)| preview);
    pool.close().await;
    result
}

#[tauri::command]
async fn generate_documents(
    request: storage::GenerateDocumentsRequest,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<Vec<storage::GeneratedDocument>, storage::StorageError> {
    if request.method == storage::GenerationMethod::Opencode && opencode::diagnostic().await.status != "ready" {
        return Err(storage::StorageError { code: "opencode_unavailable", message: "Connect OpenCode to generate documents" });
    }
    if command_store::is_session_id(&request.evaluation_id) {
        return Err(storage::StorageError { code: "session_only", message: "Connect Postgres and start a new Evaluation to save Generated Documents. Session work is not migrated." });
    }
    let (_, kinds) = storage::validate_generate_documents_request(&request)?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before generating documents.",
    })?;
    let pool = configured_pool(&store, &session).await?;
    if request.method == storage::GenerationMethod::Algorithm {
        let result = algorithm::generate(&pool, &request, &kinds).await;
        pool.close().await;
        return result;
    }
    let result = async {
        let started = std::time::Instant::now();
        let evaluation = storage::load_evaluation(&pool, &request.evaluation_id).await?;
        let accepted_report = evaluation.accepted_report.as_ref().ok_or(storage::StorageError {
            code: "conflict",
            message: "Generated Documents require an accepted Evaluation with its accepted report. Reload local history and choose an accepted Evaluation.",
        })?;
        if evaluation.lifecycle != "accepted" {
            return Err(storage::StorageError {
                code: "conflict",
                message: "Generated Documents require an accepted Evaluation with its accepted report. Reload local history and choose an accepted Evaluation.",
            });
        }
        if !request.replace_existing
            && storage::generated_documents_exist(&pool, &request.evaluation_id, &kinds).await?
        {
            return Err(storage::StorageError {
                code: "conflict",
                message: "Existing generated content is protected. Choose Replace to explicitly replace it, or keep the saved edits.",
            });
        }
        let mut model_run_ms = 0;
        let mut language_workspace = cv::load(&pool, &request.evaluation_id).await?;
        let document_language = language_workspace.language.clone();
        let mut workspace = if kinds.iter().any(|kind| kind == "cv") {
            let review_started = std::time::Instant::now();
            language_workspace.review = Some(cv::review(&config, &evaluation, &language_workspace, "").await?);
            model_run_ms += review_started.elapsed().as_millis() as i64;
            Some(language_workspace)
        } else { None };
        let temporary = tempfile::Builder::new()
            .prefix("jobfinder-frozen-documents-")
            .tempdir_in(&config.working_directory)
            .map_err(|_| storage::StorageError {
                code: "unavailable",
                message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
            })?;
        let mapping = frozen_snapshot_mapping(temporary.path(), &evaluation.snapshots)?;
        let mut prompt = opencode::documents_prompt(
            &evaluation.posting,
            accepted_report,
            &temporary.path().to_string_lossy(),
            &mapping,
            &kinds,
        );
        prompt.push_str(&format!("\nWrite BOTH document kinds in {}.\n", if document_language == "de" { "German" } else { "English" }));
        if let Some(workspace) = &workspace {
            prompt.push_str(&cv::generation_instructions(&evaluation, workspace, workspace.review.as_ref().unwrap()));
        }
        let identities = mapping.iter().map(|(source, _)| source.clone()).collect();
        let prompt_build_ms = started.elapsed().as_millis() as i64 - model_run_ms;
        let model_started = std::time::Instant::now();
        let run_result = opencode::run_trusted(&config, &prompt, None, identities, None, |_| {}).await;
        model_run_ms += model_started.elapsed().as_millis() as i64;
        let normalization_started = std::time::Instant::now();
        let cleanup = temporary.close();
        if cleanup.is_err() {
            return Err(storage::StorageError {
                code: "unavailable",
                message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
            });
        }
        let output = run_result.map_err(|_| storage::StorageError {
            code: "invalid",
            message: "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying.",
        })?;
        if output.outcome == "unavailable" || output.outcome == "incompatible_version" {
            return Err(storage::StorageError {
                code: "opencode_unavailable",
                message: "Document generation requires OpenCode on PATH. Install it and retry; Jev Evaluation does not require OpenCode.",
            });
        }
        let documents = output.documents.ok_or(storage::StorageError {
            code: "invalid",
            message: "Generated Documents could not be validated. Keep existing content and retry generation from the accepted Evaluation.",
        })?;
        if output.lifecycle != "completed"
            || documents.len() != kinds.len()
            || documents.iter().any(|document| !kinds.contains(&document.kind))
        {
            return Err(storage::StorageError {
                code: "invalid",
                message: "Generated Documents could not be validated. Keep existing content and retry generation from the accepted Evaluation.",
            });
        }
        let mut review_ms = 0;
        if let Some(workspace) = &mut workspace {
            let content = &documents.iter().find(|d| d.kind == "cv").unwrap().content;
            let review_started = std::time::Instant::now();
            let checked = cv::review(&config, &evaluation, workspace, content).await?;
            review_ms = review_started.elapsed().as_millis() as i64;
            model_run_ms += review_ms;
            if !checked.safe_to_generate() {
                return Err(storage::StorageError { code: "unsupported_cv", message: "The generated CV contained unsupported claims and was not saved. Existing edits are preserved. Review CV facts and retry." });
            }
            workspace.review = Some(checked);
        }
        storage::persist_generated_documents(
            &pool,
            &request.evaluation_id,
            documents
                .into_iter()
                .map(|document| storage::GeneratedDocumentInput {
                    kind: document.kind,
                    content: document.content,
                })
                .collect(),
            request.replace_existing,
            storage::DocumentGeneration {
                method: storage::GenerationMethod::Opencode, expected_cv_revision: None,
                prompt, model: output.resolved_model.unwrap_or_else(|| "unknown".into()),
                effort: output.effort.unwrap_or_else(|| "unknown".into()), duration_ms: started.elapsed().as_millis() as i64,
                report_run_id: evaluation.report_run_id.clone(), cv_workspace: workspace,
                library_revision: None,
                expected_documents: evaluation.documents.iter().filter(|d| kinds.contains(&d.kind)).map(|d| (d.kind.clone(), d.updated_at.clone())).collect(),
                prompt_build_ms, model_run_ms, normalization_ms: normalization_started.elapsed().as_millis() as i64 - review_ms,
            },
        )
        .await
    }
    .await;
    pool.close().await;
    result
}

#[tauri::command]
async fn save_generated_document(
    evaluation_id: String,
    document_id: String,
    content: String,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<storage::GeneratedDocument, storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result =
        storage::save_generated_document(&pool, &evaluation_id, &document_id, content).await;
    pool.close().await;
    result
}

#[tauri::command(rename_all = "snake_case")]
async fn load_evaluation(
    evaluation_id: String,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.load(&evaluation_id).await;
    backend.close().await;
    result
}

#[tauri::command]
async fn list_evaluations(
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<Vec<storage::EvaluationHistory>, storage::StorageError> {
    if store.load().config.is_none() { return Ok(vec![]); }
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.list().await;
    backend.close().await;
    result
}

#[tauri::command]
async fn delete_evaluation(
    evaluation_id: String,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<(), storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result = storage::delete_evaluation(&pool, &evaluation_id).await;
    pool.close().await;
    result
}

fn main() {
    // Fail closed before any window/WebView2 starts: a custom profile location
    // would bypass Store persistence-boundary validation. Value withheld.
    if setup::webview_override_present(std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").as_deref()) {
        eprintln!("Unsupported WEBVIEW2_USER_DATA_FOLDER override is set. Unset it and restart jobFinder so the default WebView2 data folder is used; custom profile locations are rejected to keep configured directories read-only.");
        std::process::exit(1);
    }
    tauri::Builder::default()
        .setup(|app| {
            secrets::initialize(app.config().identifier.clone());
            // With no dataDirectory override, Tauri passes app_local_data_dir directly to WebView2.
            app.manage(Store::new(
                app.path().app_config_dir()?,
                app.path().app_local_data_dir()?,
            ));
            app.manage(ActiveRuns::default());
            app.manage(Session::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            save_jev_key,
            provision_database,
            run_diagnostics,
            run_opencode,
            snapshot_sources,
            create_evaluation,
            persist_run,
            start_evaluation,
            cancel_active_evaluation,
            retry_evaluation,
            recalculate_evaluation,
            generate_documents,
            application_content_library,
            preview_content_selection,
            cv_workspace,
            save_generated_document,
            load_evaluation,
            list_evaluations,
            delete_evaluation,
            remember_qualification,
            list_remembered_qualifications,
            delete_remembered_qualification
        ])
        .run(tauri::generate_context!())
        .expect("Unable to start jobFinder desktop runtime");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    pub(super) static ENGINE_ENV: Mutex<()> = Mutex::new(());

    #[test]
    fn jev_key_validation_matches_windows_credential_capacity() {
        assert_eq!(save_jev_key("x".repeat(1281)).status, "invalid");
        assert_eq!(save_jev_key("\u{1f512}".repeat(641)).status, "invalid");
        assert_eq!(save_jev_key("key\nvalue".into()).status, "invalid");
        assert_eq!(save_jev_key("   ".into()).status, "invalid");
    }

    #[test]
    fn cancellation_handoff_discards_a_late_accepted_output() {
        let active = ActiveRuns::default();
        let _cancellation = active.begin().unwrap();
        assert!(active.cancel());
        let output = finalize_output(
            opencode::RunOutput {
                contract_version: opencode::CONTRACT_VERSION,
                lifecycle: "completed",
                outcome: "completed",
                exit_code: Some(0),
                resolved_model: Some("provider/model".into()),
                effort: Some("high".into()),
                report: Some(json!({ "late": true })),
                documents: None,
                diagnostics: Vec::new(),
            },
            active.complete(),
        );
        assert_eq!(
            (output.lifecycle, output.outcome),
            ("cancelled", "cancelled")
        );
        assert!(output.report.is_none());
    }

    #[test]
    fn zero_timeout_is_rejected_before_any_evaluation_is_created() {
        assert_eq!(validate_timeout(Some(0)).unwrap_err().code, "invalid");
        assert!(validate_timeout(None).is_ok());
    }

    #[test]
    fn command_smoke_load_save_reload_and_first_run_diagnostics() {
        let temp = tempfile::tempdir().unwrap();
        let sources = temp.path().join("sources");
        let working = temp.path().join("working");
        std::fs::create_dir(&sources).unwrap();
        std::fs::create_dir(&working).unwrap();
        let app = tauri::test::mock_builder()
            .manage(Store::new(
                temp.path().join("app"),
                temp.path().join("webview"),
            ))
            .manage(ActiveRuns::default())
            .manage(Session::default())
            .invoke_handler(tauri::generate_handler![
                load_config,
                save_config,
                run_diagnostics,
                run_opencode,
                snapshot_sources,
                create_evaluation,
                persist_run,
                start_evaluation,
                cancel_active_evaluation,
                retry_evaluation,
                generate_documents,
                application_content_library,
                preview_content_selection,
                cv_workspace,
                save_generated_document,
                load_evaluation,
                list_evaluations,
                delete_evaluation
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let call = |cmd: &str, body: Value| -> Result<Value, Value> {
            tauri::test::get_ipc_response(
                &webview,
                tauri::webview::InvokeRequest {
                    cmd: cmd.into(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "http://tauri.localhost".parse().unwrap(),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.into(),
                },
            )
            .map(|response| response.deserialize().unwrap())
        };
        assert_eq!(
            call("load_config", json!({})).unwrap()["diagnostic"]["status"],
            "missing"
        );
        // With no saved configuration this cannot connect to any database.
        let checks = call("run_diagnostics", json!({})).unwrap();
        assert_eq!(checks[0]["status"], "missing");
        assert_eq!(checks[1]["id"], "opencode");
        assert!(checks[1]["message"].as_str().unwrap().contains("OpenCode"));
        assert_eq!(checks[2]["status"], "missing");
        assert_eq!(checks[3]["status"], "missing");
        assert!(checks[3]["message"]
            .as_str()
            .unwrap()
            .contains("automatically"));
        let config = json!({
            "schemaVersion": 2,
            "repository": sources, "workingDirectory": working, "dbHost": "127.0.0.1",
            "careerMaterialPaths": [sources.join("cv.md")], "dbPort": 5432, "dbName": "disposable",
            "dbUser": "test_user"
        });
        std::fs::write(sources.join("cv.md"), b"frozen cv").unwrap();
        let mut permissions = std::fs::metadata(sources.join("cv.md"))
            .unwrap()
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(sources.join("cv.md"), permissions).unwrap();
        assert_eq!(
            call("save_config", json!({ "config": config })).unwrap()["status"],
            "ready"
        );
        assert_eq!(call("load_config", json!({})).unwrap()["config"], config);
        let snapshots = call(
            "snapshot_sources",
            json!({ "paths": [sources.join("cv.md")] }),
        )
        .unwrap();
        assert_eq!(
            snapshots[0]["content"],
            json!([102, 114, 111, 122, 101, 110, 32, 99, 118])
        );
        assert_eq!(std::fs::read(sources.join("cv.md")).unwrap(), b"frozen cv");
        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("secret.md"), b"SECRET").unwrap();
        assert_eq!(
            call(
                "snapshot_sources",
                json!({ "paths": [outside.join("secret.md")] }),
            )
            .unwrap_err()["code"],
            "denied"
        );
        assert_eq!(
            call(
                "snapshot_sources",
                json!({ "paths": [sources.join("..\\outside\\secret.md")] }),
            )
            .unwrap_err()["code"],
            "invalid"
        );
        #[cfg(windows)]
        {
            let link = sources.join("escape");
            setup::tests::junction(&link, &outside);
            assert_eq!(
                call(
                    "snapshot_sources",
                    json!({ "paths": [link.join("secret.md")] }),
                )
                .unwrap_err()["code"],
                "denied"
            );
        }
        assert_eq!(
            serde_json::to_value(
                Store::new(temp.path().join("app"), temp.path().join("webview")).load()
            )
            .unwrap()["config"],
            config
        );
        let mut invalid = config.clone();
        invalid["dbHost"] = "postgres://user:SECRET@remote/db".into();
        let rejected = call("save_config", json!({ "config": invalid })).unwrap();
        assert_eq!(rejected["status"], "invalid");
        assert!(!rejected.to_string().contains("SECRET"));
        assert_eq!(call("load_config", json!({})).unwrap()["config"], config);
    }

    #[tokio::test]
    async fn start_evaluation_accepts_a_validated_report_and_freezes_snapshots() {
        let _environment = ENGINE_ENV.lock().unwrap();
        let Ok(admin_url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; Evaluation E2E was not run.");
            return;
        };
        let parsed = url::Url::parse(&admin_url).expect("invalid test admin URL");
        let password = parsed.password().unwrap_or("").to_string();
        let password_env = if password.is_empty() {
            String::new()
        } else {
            std::env::set_var("JOBFINDER_TEST_DB_PASSWORD", &password);
            "JOBFINDER_TEST_DB_PASSWORD".to_string()
        };
        let admin_db = parsed.path().trim_start_matches('/').to_string();
        let host = parsed.host_str().unwrap_or("127.0.0.1").to_string();
        if !matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost") {
            eprintln!("SKIP: admin URL is not loopback; bounded config rejects it.");
            return;
        }
        let port = parsed.port().unwrap_or(5432);
        let user = parsed.username().to_string();
        let database = format!(
            "jobfinder_eval_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let admin_options: sqlx::postgres::PgConnectOptions =
            admin_url.parse().expect("invalid test admin URL");
        let admin = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_with(admin_options.clone())
            .await
            .expect("connect test admin database");
        sqlx::Executor::execute(&admin, format!("CREATE DATABASE \"{database}\"").as_str())
            .await
            .expect("create disposable database");
        let temp = tempfile::tempdir().unwrap();
        let sources = temp.path().join("sources");
        let working = temp.path().join("working");
        std::fs::create_dir(&sources).unwrap();
        std::fs::create_dir(&working).unwrap();
        let source_bytes: &[u8] = b"Senior engineer posting frozen evidence";
        std::fs::write(sources.join("cv.md"), source_bytes).unwrap();
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let captured = events.clone();
        let app = tauri::test::mock_builder()
            .channel_interceptor(move |_, _, _, body| {
                if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                    if let Ok(value) = serde_json::from_str::<Value>(json) {
                        captured.lock().unwrap().push(value);
                    }
                }
                true
            })
            .manage(Store::new(
                temp.path().join("app"),
                temp.path().join("webview"),
            ))
            .manage(ActiveRuns::default())
            .manage(Session::default())
            .invoke_handler(tauri::generate_handler![
                load_config,
                save_config,
                run_diagnostics,
                run_opencode,
                snapshot_sources,
                create_evaluation,
                persist_run,
                start_evaluation,
                cancel_active_evaluation,
                retry_evaluation,
                recalculate_evaluation,
                generate_documents,
                application_content_library,
                preview_content_selection,
                cv_workspace,
                save_generated_document,
                load_evaluation,
                list_evaluations,
                delete_evaluation
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let call = |cmd: &str, body: Value| -> Result<Value, Value> {
            tauri::test::get_ipc_response(
                &webview,
                tauri::webview::InvokeRequest {
                    cmd: cmd.into(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "http://tauri.localhost".parse().unwrap(),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.into(),
                },
            )
            .map(|response| response.deserialize().unwrap())
        };
        let outcome = (|| -> Result<(), String> {
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
            let fallback_config = json!({
                "schemaVersion": 2, "repository": sources, "workingDirectory": working,
                "careerMaterialPaths": [sources.join("cv.md")], "dbHost": host, "dbPort": port,
                "dbName": format!("{database}_absent"), "dbUser": user,
            });
            if call("save_config", json!({"config": fallback_config})).map_err(|e| e.to_string())?["status"] != "ready" {
                return Err("fallback setup was not ready".into());
            }
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let session_evaluation = call("start_evaluation", json!({
                "posting": "Rust systems experience", "paths": [sources.join("cv.md")],
                "timeout_ms": null, "on_event": "__CHANNEL__:20",
            })).map_err(|e| e.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if !session_evaluation["id"].as_str().is_some_and(command_store::is_session_id) {
                return Err("expected a session Evaluation before connecting Postgres".into());
            }
            // Include a failed Run in the work abandoned on upgrade.
            secrets::set(secrets::JEV, "").unwrap();
            let session_failure = call("start_evaluation", json!({
                "posting": "Rust systems experience", "paths": [sources.join("cv.md")],
                "timeout_ms": null, "on_event": "__CHANNEL__:21",
            })).map_err(|e| e.to_string())?;
            if session_failure["runs"][0]["lifecycle"] != "failed" || !session_failure["acceptedReport"].is_null() {
                return Err("missing engine key must fail closed in session".into());
            }
            let config = json!({
                "repository": sources, "workingDirectory": working,
                "careerMaterialPaths": [sources.join("cv.md")],
                "dbHost": host, "dbPort": port, "dbName": database,
                "dbUser": user, "passwordEnv": password_env,
            });
            if call("save_config", json!({ "config": config }))
                .map_err(|error| error.to_string())?["status"]
                != "ready"
            {
                return Err("save_config was not ready".into());
            }
            let checks = call("run_diagnostics", json!({})).map_err(|e| e.to_string())?;
            if !checks.as_array().unwrap().iter().any(|c| c["id"] == "migrations" && c["status"] == "ready") {
                return Err("Postgres diagnostics must connect the store".into());
            }
            if call("list_evaluations", json!({})).map_err(|e| e.to_string())? != json!([])
                || !call("load_evaluation", json!({"evaluation_id": session_evaluation["id"]})).is_err_and(|e| e["code"] == "not_found") {
                return Err("connecting Postgres must discard session work without migrating history".into());
            }
            if !call("load_evaluation", json!({"evaluation_id": session_failure["id"]})).is_err_and(|e| e["code"] == "not_found")
                || !call("recalculate_evaluation", json!({
                    "evaluation_id": session_evaluation["id"], "prior_run_id": session_evaluation["reportRunId"],
                    "confirmations": [{"criterionIndex": 0, "verdict": "have"}],
                })).is_err_and(|e| e["code"] == "not_found") {
                return Err("discarded session Runs must not be loadable or recalculable".into());
            }
            // Switching back cannot resurrect discarded session data or migrate it into history.
            if call("save_config", json!({"config": fallback_config})).map_err(|e| e.to_string())?["status"] != "ready"
                || !call("load_evaluation", json!({"evaluation_id": session_evaluation["id"]})).is_err_and(|e| e["code"] == "not_found")
                || call("save_config", json!({"config": config})).map_err(|e| e.to_string())?["status"] != "ready" {
                return Err("discarded session work must stay unavailable after disconnecting Postgres".into());
            }
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let evaluation = call(
                "start_evaluation",
                json!({
                    "posting": "Senior engineer posting",
                    "paths": [sources.join("cv.md")],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:7",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if evaluation["lifecycle"] != "accepted" {
                return Err(format!(
                    "expected accepted, got {}",
                    evaluation["lifecycle"]
                ));
            }
            if evaluation["acceptedReport"]["score"] != 100 {
                return Err("expected aggregated score 100".into());
            }
            if evaluation["runs"][0]["promptVersion"] != "evaluation.jev.v2"
                || evaluation["runs"][0]["contractVersion"] != "jobfinder.jev.v1"
                || evaluation["runs"][0]["effort"] != "structured-decision"
            {
                return Err("expected versioned prompt".into());
            }
            if evaluation["runs"][0]["lifecycle"] != "completed" {
                return Err("expected completed Run".into());
            }
            if evaluation["acceptedReport"]["criteria"][0]["evidence"][0]["source"]
                != evaluation["snapshots"][0]["sourcePath"]
            {
                return Err("evidence is not provenance-bound".into());
            }
            let history = call("list_evaluations", json!({})).map_err(|error| error.to_string())?;
            if history.as_array().map_or(0, Vec::len) != 1
                || history[0]["id"] != evaluation["id"]
                || history[0]["title"] != "Senior engineer posting"
                || history[0]["score"] != 100
                || history[0]["recommendation"] != "Strong match"
                || history[0].get("acceptedReport").is_some()
                || history[0].get("runs").is_some()
                || history[0].get("snapshots").is_some()
            {
                return Err("history did not return an isolated Evaluation summary".into());
            }
            let kinds: Vec<String> = events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|event| event.get("type")?.as_str().map(str::to_string))
                .collect();
            if !kinds.iter().any(|kind| kind == "started")
                || !kinds.iter().any(|kind| kind == "finished")
            {
                return Err(format!("missing streamed lifecycle: {kinds:?}"));
            }
            if std::fs::read(sources.join("cv.md"))
                .map_err(|error| error.to_string())?
                .as_slice()
                != source_bytes
            {
                return Err("generation setup changed the source file".into());
            }
            for kinds in [json!(["cv"]), json!(["cover_letter"]), json!(["cv", "cover_letter"])] {
                let unavailable = call("generate_documents", json!({"request": {"evaluationId": evaluation["id"], "kinds": kinds, "replaceExisting": false, "method":"opencode"}})).unwrap_err();
                if unavailable["code"] != "opencode_unavailable"
                    || unavailable["message"] != "Connect OpenCode to generate documents"
                {
                    return Err(
                        "missing OpenCode did not return clean document-only guidance".into(),
                    );
                }
            }
            if call("load_evaluation", json!({"evaluation_id": evaluation["id"]})).map_err(|e| e.to_string())? != evaluation {
                return Err("blocked generation changed the accepted Evaluation or produced a document".into());
            }
            if std::fs::read_dir(&working).map_err(|e| e.to_string())?.next().is_some() {
                return Err("blocked generation left files in the working directory".into());
            }
            // Algorithm must work while OpenCode is explicitly unavailable, with durable approvals.
            let (fixture, mut selection, _) = algorithm::tests::fixture();
            let mut library = call("application_content_library", json!({"request":{"action":"save", "revision":0, "content":fixture.content}})).map_err(|e| e.to_string())?;
            if library["content"]["facts"][0]["approved"] != false {
                return Err("saving content must not grant approval".into());
            }
            for id in ["name", "email", "role", "body-a", "body-b", "bullet"] {
                library = call("application_content_library", json!({"request":{"action":"approve", "revision":library["revision"], "id":id, "language":"en", "approved":true}})).map_err(|e| e.to_string())?;
            }
            selection.revision = library["revision"].as_i64().unwrap();
            selection.report_run_id = evaluation["reportRunId"].as_str().unwrap().into();
            let request = json!({"evaluationId":evaluation["id"], "kinds":["cv","cover_letter"], "replaceExisting":false, "selection":selection});
            let algorithm_documents = call("generate_documents", json!({"request":request})).map_err(|e| e.to_string())?;
            if algorithm_documents.as_array().map_or(0, Vec::len) != 2 { return Err("algorithm must generate both documents".into()); }
            let generated = call("load_evaluation", json!({"evaluation_id":evaluation["id"]})).map_err(|e| e.to_string())?;
            let algorithm_run = generated["runs"].as_array().unwrap().last().unwrap();
            let provenance: Value = serde_json::from_str(algorithm_run["prompt"].as_str().unwrap()).map_err(|e| e.to_string())?;
            if algorithm_run["model"] != "jobfinder.algorithm" || provenance["method"] != "algorithm" || provenance["contentSelection"]["revision"] != library["revision"] || provenance["structures"].as_array().map_or(0, Vec::len) != 2 {
                return Err("missing algorithm Run provenance".into());
            }
            if call("generate_documents", json!({"request":request})).unwrap_err()["code"] != "conflict" { return Err("algorithm overwrote existing documents".into()); }
            let withdrawn = call("application_content_library", json!({"request":{"action":"approve", "revision":library["revision"], "id":"role", "language":"en", "approved":false}})).map_err(|e| e.to_string())?;
            let unchanged = call("load_evaluation", json!({"evaluation_id":evaluation["id"]})).map_err(|e| e.to_string())?;
            if unchanged["documents"] != generated["documents"] || unchanged["acceptedReport"] != evaluation["acceptedReport"] { return Err("library edit rewrote history or scores".into()); }
            let mut replacement = request.clone(); replacement["replaceExisting"] = true.into();
            if call("generate_documents", json!({"request":replacement})).unwrap_err()["code"] != "stale_library" { return Err("stale selection was reused".into()); }
            if withdrawn["content"]["passages"].as_array().unwrap().iter().any(|p| p["variants"]["en"]["approved"] == true) { return Err("withdrawing facts must withdraw dependent passages".into()); }
            let facts = json!([
                {"id":"location-1","kind":"location","statement":"Currently in Berlin","start":null,"end":null,"ongoing":false,"reuse":false,"replaces":[]},
                {"id":"role-1","kind":"experience","statement":"Software internship","start":"2020-01","end":"2020-12","ongoing":false,"reuse":true,"replaces":[]}
            ]);
            let confirmed = call("cv_workspace", json!({"request":{"evaluationId":evaluation["id"],"revision":0,"action":"saveFacts","language":"de","facts":facts}})).map_err(|e| e.to_string())?;
            if confirmed["workspace"]["language"] != "de" || confirmed["reusable"].as_array().map_or(0, Vec::len) != 1 {
                return Err("CV facts did not preserve language or opt-in reuse".into());
            }
            if call("cv_workspace", json!({"request":{"evaluationId":evaluation["id"],"revision":0,"action":"saveFacts","language":"en","facts":[]}})).unwrap_err()["code"] != "stale_cv" {
                return Err("stale CV facts overwrote confirmed details".into());
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let documents = call(
                "generate_documents",
                json!({
                    "request": {
                        "evaluationId": evaluation["id"],
                        "kinds": ["cv", "cover_letter"],
                        "replaceExisting": true,
                        "method": "opencode",
                    },
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            let documents = documents
                .as_array()
                .ok_or_else(|| "generated documents were not an array".to_string())?;
            if documents.len() != 2
                || !documents.iter().any(|document| document["kind"] == "cv")
                || !documents
                    .iter()
                    .any(|document| document["kind"] == "cover_letter")
            {
                return Err(format!(
                    "expected generated CV and cover letter, got {documents:?}"
                ));
            }
            if std::fs::read(sources.join("cv.md"))
                .map_err(|error| error.to_string())?
                .as_slice()
                != source_bytes
            {
                return Err("generation changed the source file".into());
            }
            let reloaded = call(
                "load_evaluation",
                json!({ "evaluation_id": evaluation["id"] }),
            )
            .map_err(|error| error.to_string())?;
            for field in ["posting", "snapshots", "lifecycle", "acceptedReport", "reportRunId"] {
                if reloaded[field] != evaluation[field] {
                    return Err(format!("document generation changed Evaluation {field}"));
                }
            }
            if reloaded["documents"].as_array().map_or(0, Vec::len) != 2 {
                return Err("generated documents did not survive reload".into());
            }
            let cv = documents
                .iter()
                .find(|document| document["kind"] == "cv")
                .ok_or_else(|| "generated CV was missing".to_string())?;
            let saved = call(
                "save_generated_document",
                json!({
                    "evaluationId": evaluation["id"],
                    "documentId": cv["id"],
                    "content": "# Edited CV",
                }),
            )
            .map_err(|error| error.to_string())?;
            if saved["content"] != "# Edited CV" {
                return Err("generated document save did not return edited content".into());
            }
            let before_correction = call("cv_workspace", json!({"request":{"evaluationId":evaluation["id"],"revision":0,"action":"load"}})).map_err(|e| e.to_string())?;
            if before_correction["workspace"]["review"]["content"] != cv["content"] || before_correction["workspace"]["facts"] != facts {
                return Err("generation review or confirmed facts were not retained".into());
            }
            let mut corrected = facts.clone();
            corrected[0]["statement"] = json!("Currently in Munich");
            corrected[0]["replaces"] = json!(["Currently in Berlin"]);
            let correction = call("cv_workspace", json!({"request":{"evaluationId":evaluation["id"],"revision":before_correction["workspace"]["revision"],"action":"saveFacts","language":"de","facts":corrected}})).map_err(|e| e.to_string())?;
            if correction["workspace"]["review"]["stale"] != true {
                return Err("a fact correction hid or silently reused an old review".into());
            }
            let reloaded = call(
                "load_evaluation",
                json!({ "evaluation_id": evaluation["id"] }),
            )
            .map_err(|error| error.to_string())?;
            if !reloaded["documents"].as_array().is_some_and(|documents| {
                documents.iter().any(|document| {
                    document["id"] == cv["id"] && document["content"] == "# Edited CV"
                })
            }) {
                return Err("generated document save did not persist".into());
            }
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let second_accepted = call(
                "start_evaluation",
                json!({
                    "posting": "Second accepted posting",
                    "paths": [sources.join("cv.md")],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:12",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if second_accepted["lifecycle"] != "accepted" {
                return Err("second Evaluation was not accepted".into());
            }
            let future = call("cv_workspace", json!({"request":{"evaluationId":second_accepted["id"],"revision":0,"action":"load"}})).map_err(|e| e.to_string())?;
            if future["workspace"]["facts"] != json!([]) || future["reusable"].as_array().map_or(0, Vec::len) != 1 || future["reusable"][0]["id"] != "role-1" {
                return Err("future CV silently reused facts or leaked a CV-only detail".into());
            }
            call("cv_workspace", json!({"request":{"evaluationId":evaluation["id"],"revision":correction["workspace"]["revision"],"action":"forget","id":"role-1"}})).map_err(|e| e.to_string())?;
            let no_reuse = call("cv_workspace", json!({"request":{"evaluationId":evaluation["id"],"revision":correction["workspace"]["revision"],"action":"saveFacts","language":"en","facts":corrected}})).map_err(|e| e.to_string())?;
            if no_reuse["reusable"] != json!([]) { return Err("saving unrelated CV settings restored a forgotten reusable fact".into()); }
            if call(
                "save_generated_document",
                json!({
                    "evaluationId": second_accepted["id"],
                    "documentId": cv["id"],
                    "content": "cross-Evaluation edit",
                }),
            )
            .unwrap_err()["code"]
                != "not_found"
            {
                return Err("Generated Document ownership was not enforced".into());
            }
            // Retry uses the persisted Evaluation, including the posting and
            // frozen snapshots, rather than the live source file.
            std::fs::write(sources.join("cv.md"), b"live content changed")
                .map_err(|error| error.to_string())?;
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let retried = call(
                "retry_evaluation",
                json!({
                    "evaluation_id": evaluation["id"],
                    "prior_run_id": evaluation["runs"][0]["id"],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:9",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if retried["runs"].as_array().map_or(0, Vec::len) != 4
                || retried["runs"][3]["priorRunId"] != evaluation["runs"][0]["id"]
                || retried["snapshots"][0]["content"] != json!(source_bytes)
                || retried["acceptedReport"]["criteria"][0]["evidence"][0]["excerpt"]
                    != std::str::from_utf8(source_bytes).unwrap()
            {
                return Err("retry did not preserve the prior frozen inputs and link".into());
            }
            std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
            let failed_retry = call(
                "retry_evaluation",
                json!({
                    "evaluation_id": evaluation["id"],
                    "prior_run_id": retried["runs"][3]["id"],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:10",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if failed_retry["lifecycle"] != "accepted"
                || failed_retry["runs"][4]["lifecycle"] != "failed"
                || failed_retry["acceptedReport"] != evaluation["acceptedReport"]
            {
                return Err("a failed retry erased the prior accepted report".into());
            }
            let older = call("create_evaluation", json!({
                "posting": "Requirements:\nRust systems\nBenefits:\nFree lunch",
                "paths": [sources.join("cv.md")],
            })).map_err(|error| error.to_string())?;
            let prior = call("persist_run", json!({ "request": {
                "evaluationId": older["id"], "priorRunId": null, "prompt": "Older run",
                "promptVersion": "evaluation.jev.v1", "contractVersion": "jobfinder.jev.v1",
                "model": "fake-jev", "effort": "structured-decision", "lifecycle": "failed",
            }})).map_err(|error| error.to_string())?;
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let upgraded = call("retry_evaluation", json!({
                "evaluation_id": older["id"], "prior_run_id": prior["id"],
                "timeout_ms": null, "on_event": "__CHANNEL__:13",
            })).map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if upgraded["runs"][0]["promptVersion"] != "evaluation.jev.v1"
                || upgraded["runs"][1]["promptVersion"] != "evaluation.jev.v2"
                || upgraded["runs"][1]["priorRunId"] != prior["id"]
                || upgraded["acceptedReport"]["criteria"].as_array().map_or(0, Vec::len) != 1
                || upgraded["acceptedReport"]["criteria"][0]["title"] != "Rust systems"
            {
                return Err("retry of an older Run did not use the current filter".into());
            }
            let mut failures = Vec::new();
            for mode in [None, Some("failure")] {
                if let Some(mode) = mode { std::env::set_var("JOBFINDER_FAKE_JEV", mode); }
                else { std::env::remove_var("JOBFINDER_FAKE_JEV"); }
                let failed = call("start_evaluation", json!({
                    "posting": "Rust systems experience", "paths": [sources.join("cv.md")],
                    "timeout_ms": null, "on_event": "__CHANNEL__:8",
                })).map_err(|e| e.to_string())?;
                if failed["lifecycle"] != "failed" || !failed["acceptedReport"].is_null()
                    || !failed["reportRunId"].is_null() || failed["runs"][0]["lifecycle"] != "failed"
                    || failed["runs"][0]["diagnostics"].as_array().is_none_or(Vec::is_empty) {
                    return Err(format!("engine failure must retain a failed Run without a report: {mode:?}"));
                }
                failures.push(failed);
            }
            // A fresh application has no Session data or shared pool: failures must come from Postgres.
            let restarted = tauri::test::mock_builder()
                .manage(Store::new(temp.path().join("app"), temp.path().join("webview")))
                .manage(Session::default())
                .invoke_handler(tauri::generate_handler![load_evaluation, list_evaluations])
                .build(tauri::test::mock_context(tauri::test::noop_assets())).unwrap();
            let restarted_window = tauri::WebviewWindowBuilder::new(&restarted, "main", Default::default()).build().unwrap();
            let history = session_tests::call(&restarted_window, "list_evaluations", json!({})).map_err(|e| e.to_string())?;
            for failed in failures {
                let loaded = session_tests::call(&restarted_window, "load_evaluation", json!({"evaluation_id": failed["id"]})).map_err(|e| e.to_string())?;
                if loaded != failed || !history.as_array().unwrap().iter().any(|row|
                    row["id"] == failed["id"] && row["lifecycle"] == "failed" && row["score"].is_null()) {
                    return Err("missing-key and outage Runs must survive restart in history without scores".into());
                }
            }
            std::env::set_var("JOBFINDER_FAKE_JEV", "incomplete");
            let incomplete = call(
                "start_evaluation",
                json!({
                    "posting": "Incomplete posting",
                    "paths": [sources.join("cv.md")],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:11",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if incomplete["lifecycle"] != "incomplete" || !incomplete["acceptedReport"].is_null() {
                return Err(format!(
                    "incomplete output must persist without a report: {incomplete}"
                ));
            }
            Ok(())
        })();
        sqlx::Executor::execute(
            &admin,
            format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str(),
        )
        .await
        .expect("drop only the generated disposable database");
        admin.close().await;
        std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
        std::env::remove_var("JOBFINDER_FAKE_JEV");
        if !password_env.is_empty() {
            std::env::remove_var("JOBFINDER_TEST_DB_PASSWORD");
        }
        if let Err(error) = outcome {
            panic!("Evaluation E2E failed: {error}");
        }
        let _ = admin_db;
    }
}
