#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod opencode;
mod quality_reviews;
mod setup;
mod sources;
mod storage;

use setup::{Config, Diagnostic, Loaded, Store};
use std::{sync::Mutex, time::Instant};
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
        opencode::cancelled_output(output.diagnostics)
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
async fn run_diagnostics(store: tauri::State<'_, Store>) -> Result<Vec<Diagnostic>, ()> {
    let loaded = store.load();
    let (opencode, postgres, migrations) = tokio::join!(
        opencode::diagnostic(loaded.config.as_ref()),
        setup::postgres(loaded.config.as_ref()),
        setup::migrations(loaded.config.as_ref())
    );
    Ok(vec![loaded.diagnostic, opencode, postgres, migrations])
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

async fn configured_pool(store: &Store) -> Result<sqlx::PgPool, storage::StorageError> {
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before using Evaluation storage.",
    })?;
    storage::connect(&config).await
}

#[tauri::command]
async fn preview_quality_review(
    request: quality_reviews::QualityReviewRequest,
    store: tauri::State<'_, Store>,
    previews: tauri::State<'_, quality_reviews::PendingQualityReviews>,
) -> Result<quality_reviews::QualityReviewPreview, quality_reviews::QualityReviewError> {
    let config = store
        .load()
        .config
        .ok_or_else(quality_reviews::configuration_error)?;
    let pool = storage::connect(&config)
        .await
        .map_err(quality_reviews::storage_error)?;
    let result = quality_reviews::preview(&previews, &config, &pool, request).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn confirm_quality_review(
    preview_id: String,
    store: tauri::State<'_, Store>,
    previews: tauri::State<'_, quality_reviews::PendingQualityReviews>,
) -> Result<quality_reviews::QualityReviewConfirmation, quality_reviews::QualityReviewError> {
    let pending = previews.take(&preview_id)?;
    let config = store
        .load()
        .config
        .ok_or_else(quality_reviews::configuration_error)?;
    let pool = storage::connect(&config)
        .await
        .map_err(quality_reviews::storage_error)?;
    let result = quality_reviews::confirm(&config, &pool, pending).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn create_evaluation(
    posting: String,
    paths: Vec<String>,
    store: tauri::State<'_, Store>,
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
    let pool = storage::connect(&config).await?;
    let result = storage::create_evaluation(
        &pool,
        storage::CreateEvaluationRequest {
            posting,
            snapshots: snapshots.into_iter().map(Into::into).collect(),
        },
    )
    .await;
    pool.close().await;
    result
}

#[tauri::command]
async fn persist_run(
    request: storage::PersistRunRequest,
    store: tauri::State<'_, Store>,
) -> Result<storage::Run, storage::StorageError> {
    let pool = configured_pool(&store).await?;
    let result = storage::append_run(&pool, request).await;
    pool.close().await;
    result
}

fn frozen_dir(working: &str, evaluation_tag: &str) -> std::path::PathBuf {
    std::path::Path::new(working).join(format!("jobfinder-frozen-{evaluation_tag}"))
}

fn frozen_snapshot_mapping(
    frozen: &std::path::Path,
    snapshots: &[storage::Snapshot],
) -> Result<Vec<(String, String)>, storage::StorageError> {
    let mut mapping = Vec::with_capacity(snapshots.len());
    for (position, snapshot) in snapshots.iter().enumerate() {
        let relative = format!("snapshot-{position}.txt");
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
    pool: &sqlx::PgPool,
    config: &Config,
    evaluation: storage::Evaluation,
    prior_run_id: Option<String>,
    prompt_version: &str,
    timeout_ms: Option<u64>,
    model: Option<&str>,
    variant: Option<&str>,
    on_event: Channel<opencode::RunEvent>,
    cancellation: watch::Receiver<bool>,
    active_runs: &ActiveRuns,
) -> Result<storage::Evaluation, storage::StorageError> {
    // The model reads a temporary copy of persisted snapshots, never live paths.
    let frozen = frozen_dir(&config.working_directory, &evaluation.id);
    if std::fs::create_dir_all(&frozen).is_err() {
        active_runs.finish();
        return Err(storage::StorageError {
            code: "unavailable",
            message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
        });
    }
    let mapping = match frozen_snapshot_mapping(&frozen, &evaluation.snapshots) {
        Ok(mapping) => mapping,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&frozen);
            active_runs.finish();
            return Err(error);
        }
    };
    let prompt_started = Instant::now();
    let prompt = opencode::evaluation_prompt(
        prompt_version,
        &evaluation.posting,
        &frozen.to_string_lossy(),
        &mapping,
        &evaluation.snapshots,
    )
    .expect("validated prompt version");
    let prompt_build_ms = i64::try_from(prompt_started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let identities = mapping
        .iter()
        .map(|(original, _)| original.clone())
        .collect::<Vec<_>>();
    let result = async {
        let run_started = Instant::now();
        let run_result = opencode::run_trusted(
            config,
            &prompt,
            timeout_ms,
            model,
            variant,
            identities.clone(),
            Some(cancellation),
            |event| {
                if !matches!(&event.detail, opencode::RunEventDetail::Finished { .. }) {
                    let _ = on_event.send(event);
                }
            },
        )
        .await;
        let duration_ms = i64::try_from(run_started.elapsed().as_millis()).unwrap_or(i64::MAX);
        // This atomic handoff makes cancellation and acceptance mutually
        // exclusive: once acceptance begins, the Run is no longer cancellable.
        let completed_without_cancellation = active_runs.complete();
        let output = run_result.map_err(|_| storage::StorageError {
            code: "invalid",
            message: "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying.",
        })?;
        let mut output = finalize_output(output, completed_without_cancellation);
        let mut run_lifecycle = output.lifecycle.to_string();
        let mut evaluation_lifecycle = match run_lifecycle.as_str() {
            "completed" => "accepted",
            "failed" => "failed",
            "cancelled" => "cancelled",
            _ => "incomplete",
        };
        let normalization_started = Instant::now();
        let report = if run_lifecycle == "completed" {
            output
                .report
                .as_ref()
                .and_then(|value| opencode::normalize_accepted_report(value, &identities))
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
        let normalization_ms =
            i64::try_from(normalization_started.elapsed().as_millis()).unwrap_or(i64::MAX);
        let _ = on_event.send(opencode::finished_event(&output));
        storage::append_run_and_set_evaluation(
            pool,
            storage::PersistRunRequest {
                evaluation_id: evaluation.id.clone(),
                prior_run_id,
                purpose: "evaluation".into(),
                prompt,
                prompt_version: prompt_version.into(),
                contract_version: opencode::CONTRACT_VERSION.into(),
                model: output.resolved_model.unwrap_or("unresolved".into()),
                effort: output.effort.unwrap_or("unresolved".into()),
                lifecycle: run_lifecycle,
                duration_ms: Some(duration_ms),
                stage_timings: Some(storage::RunStageTimings {
                    prompt_build_ms,
                    model_run_ms: duration_ms,
                    normalization_ms,
                    persistence_ms: 0,
                }),
                diagnostics: output
                    .diagnostics
                    .into_iter()
                    .map(|diagnostic| storage::DiagnosticInput {
                        kind: diagnostic.stream.to_string(),
                        content: diagnostic.content,
                    })
                    .collect(),
            },
            evaluation_lifecycle,
            report,
        )
        .await?;
        storage::load_evaluation(pool, &evaluation.id).await
    }
    .await;
    let _ = std::fs::remove_dir_all(&frozen);
    result
}

#[tauri::command]
async fn start_evaluation(
    posting: String,
    paths: Vec<String>,
    timeout_ms: Option<u64>,
    model: Option<String>,
    variant: Option<String>,
    prompt_version: Option<String>,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
    active_runs: tauri::State<'_, ActiveRuns>,
) -> Result<storage::Evaluation, storage::StorageError> {
    storage::validate_submission(&posting, paths.len())?;
    validate_timeout(timeout_ms)?;
    let prompt_version = prompt_version
        .unwrap_or_else(|| opencode::DEFAULT_EVALUATION_PROMPT_VERSION.into());
    if !opencode::is_evaluation_prompt_version(&prompt_version) {
        return Err(storage::StorageError {
            code: "invalid",
            message: "The Evaluation prompt version is invalid. Choose the control or inline-context version and retry.",
        });
    }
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
    if prompt_version == opencode::INLINE_EVALUATION_PROMPT_VERSION {
        let source_mapping = snapshots
            .iter()
            .map(|snapshot| (snapshot.source_path.clone(), String::new()))
            .collect::<Vec<_>>();
        let contents = snapshots
            .iter()
            .map(|snapshot| snapshot.content.as_slice())
            .collect::<Vec<_>>();
        if !opencode::inline_evaluation_prompt_fits(&posting, &source_mapping, &contents) {
            active_runs.finish();
            return Err(storage::StorageError {
                code: "invalid",
                message: "The inline Evaluation prompt requires UTF-8 source files and must not exceed 1 MiB. Select smaller text files, or use the control prompt.",
            });
        }
    }
    let pool = match storage::connect(&config).await {
        Ok(pool) => pool,
        Err(error) => {
            active_runs.finish();
            return Err(error);
        }
    };
    let created = storage::create_evaluation(
        &pool,
        storage::CreateEvaluationRequest {
            posting: posting.clone(),
            snapshots: snapshots.into_iter().map(Into::into).collect(),
        },
    )
    .await;
    let evaluation = match created {
        Ok(evaluation) => evaluation,
        Err(error) => {
            pool.close().await;
            active_runs.finish();
            return Err(error);
        }
    };
    let loaded = execute_evaluation(
        &pool,
        &config,
        evaluation,
        None,
        &prompt_version,
        timeout_ms,
        model.as_deref(),
        variant.as_deref(),
        on_event,
        cancellation,
        &active_runs,
    )
    .await;
    pool.close().await;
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

#[tauri::command]
async fn retry_evaluation(
    evaluation_id: String,
    prior_run_id: String,
    timeout_ms: Option<u64>,
    model: Option<String>,
    variant: Option<String>,
    prompt_version: Option<String>,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
    active_runs: tauri::State<'_, ActiveRuns>,
) -> Result<storage::Evaluation, storage::StorageError> {
    validate_timeout(timeout_ms)?;
    let prompt_version = prompt_version
        .unwrap_or_else(|| opencode::DEFAULT_EVALUATION_PROMPT_VERSION.into());
    if !opencode::is_evaluation_prompt_version(&prompt_version) {
        return Err(storage::StorageError {
            code: "invalid",
            message: "The Evaluation prompt version is invalid. Choose the control or inline-context version and retry.",
        });
    }
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before retrying an Evaluation.",
    })?;
    let cancellation = active_runs.begin()?;
    let pool = match storage::connect(&config).await {
        Ok(pool) => pool,
        Err(error) => {
            active_runs.finish();
            return Err(error);
        }
    };
    let evaluation = match storage::load_evaluation(&pool, &evaluation_id).await {
        Ok(evaluation) => evaluation,
        Err(error) => {
            pool.close().await;
            active_runs.finish();
            return Err(error);
        }
    };
    if !evaluation
        .runs
        .iter()
        .any(|run| run.id == prior_run_id && run.purpose == "evaluation")
    {
        pool.close().await;
        active_runs.finish();
        return Err(storage::StorageError {
            code: "conflict",
            message: "The prior Run is not an Evaluation Run. Reload local history and retry from an Evaluation Run.",
        });
    }
    if prompt_version == opencode::INLINE_EVALUATION_PROMPT_VERSION {
        let mapping = evaluation
            .snapshots
            .iter()
            .map(|snapshot| (snapshot.source_path.clone(), String::new()))
            .collect::<Vec<_>>();
        let contents = evaluation
            .snapshots
            .iter()
            .map(|snapshot| snapshot.content.as_slice())
            .collect::<Vec<_>>();
        if !opencode::inline_evaluation_prompt_fits(&evaluation.posting, &mapping, &contents) {
            pool.close().await;
            active_runs.finish();
            return Err(storage::StorageError {
                code: "invalid",
                message: "The inline Evaluation prompt requires UTF-8 source files and must not exceed 1 MiB. Select the control prompt and retry.",
            });
        }
    }
    let result = execute_evaluation(
        &pool,
        &config,
        evaluation,
        Some(prior_run_id),
        &prompt_version,
        timeout_ms,
        model.as_deref(),
        variant.as_deref(),
        on_event,
        cancellation,
        &active_runs,
    )
    .await;
    pool.close().await;
    result
}

#[tauri::command]
async fn generate_documents(
    request: storage::GenerateDocumentsRequest,
    store: tauri::State<'_, Store>,
) -> Result<Vec<storage::GeneratedDocument>, storage::StorageError> {
    let (_, kinds) = storage::validate_generate_documents_request(&request)?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before generating documents.",
    })?;
    let pool = storage::connect(&config).await?;
    let result = async {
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
        let temporary = tempfile::Builder::new()
            .prefix("jobfinder-frozen-documents-")
            .tempdir_in(&config.working_directory)
            .map_err(|_| storage::StorageError {
                code: "unavailable",
                message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
            })?;
        let mapping = frozen_snapshot_mapping(temporary.path(), &evaluation.snapshots)?;
        let prompt = opencode::documents_prompt(
            &evaluation.posting,
            accepted_report,
            &temporary.path().to_string_lossy(),
            &mapping,
            &kinds,
        );
        let identities = mapping.iter().map(|(source, _)| source.clone()).collect();
        let run_started = Instant::now();
        let run_result = opencode::run_trusted(&config, &prompt, None, None, None, identities, None, |_| {}).await;
        let duration_ms = i64::try_from(run_started.elapsed().as_millis()).unwrap_or(i64::MAX);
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
        let lifecycle = output.lifecycle.to_string();
        let contract_version = output.contract_version;
        let model = output.resolved_model.unwrap_or("unresolved".into());
        let effort = output.effort.unwrap_or("unresolved".into());
        let diagnostics = output
            .diagnostics
            .into_iter()
            .map(|diagnostic| storage::DiagnosticInput {
                kind: diagnostic.stream.to_string(),
                content: diagnostic.content,
            })
            .collect();
        let documents = output.documents.ok_or(storage::StorageError {
            code: "invalid",
            message: "Generated Documents could not be validated. Keep existing content and retry generation from the accepted Evaluation.",
        })?;
        if lifecycle != "completed"
            || documents.len() != kinds.len()
            || documents.iter().any(|document| !kinds.contains(&document.kind))
        {
            return Err(storage::StorageError {
                code: "invalid",
                message: "Generated Documents could not be validated. Keep existing content and retry generation from the accepted Evaluation.",
            });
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
            storage::PersistRunRequest {
                evaluation_id: request.evaluation_id.clone(),
                prior_run_id: None,
                purpose: "document_generation".into(),
                prompt,
                prompt_version: opencode::DOCUMENTS_PROMPT_VERSION.into(),
                contract_version: contract_version.into(),
                model,
                effort,
                lifecycle,
                duration_ms: Some(duration_ms),
                stage_timings: None,
                diagnostics,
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
) -> Result<storage::GeneratedDocument, storage::StorageError> {
    let pool = configured_pool(&store).await?;
    let result =
        storage::save_generated_document(&pool, &evaluation_id, &document_id, content).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn load_evaluation(
    evaluation_id: String,
    store: tauri::State<'_, Store>,
) -> Result<storage::Evaluation, storage::StorageError> {
    let pool = configured_pool(&store).await?;
    let result = storage::load_evaluation(&pool, &evaluation_id).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn list_evaluations(
    store: tauri::State<'_, Store>,
) -> Result<Vec<storage::EvaluationHistory>, storage::StorageError> {
    let pool = configured_pool(&store).await?;
    let result = storage::list_evaluations(&pool).await;
    pool.close().await;
    result
}

#[tauri::command]
async fn delete_evaluation(
    evaluation_id: String,
    store: tauri::State<'_, Store>,
) -> Result<(), storage::StorageError> {
    let pool = configured_pool(&store).await?;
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
            // With no dataDirectory override, Tauri passes app_local_data_dir directly to WebView2.
            app.manage(Store::new(
                app.path().app_config_dir()?,
                app.path().app_local_data_dir()?,
            ));
            app.manage(ActiveRuns::default());
            app.manage(quality_reviews::PendingQualityReviews::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            run_diagnostics,
            run_opencode,
            snapshot_sources,
            preview_quality_review,
            confirm_quality_review,
            create_evaluation,
            persist_run,
            start_evaluation,
            cancel_active_evaluation,
            retry_evaluation,
            generate_documents,
            save_generated_document,
            load_evaluation,
            list_evaluations,
            delete_evaluation
        ])
        .run(tauri::generate_context!())
        .expect("Unable to start jobFinder desktop runtime");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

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
    fn frozen_snapshots_use_text_filenames() {
        let temporary = tempfile::tempdir().unwrap();
        let snapshots = vec![storage::Snapshot {
            position: 0,
            source_path: "career/profile.md".into(),
            content: b"Frozen CV".to_vec(),
            byte_length: 9,
            modified_unix_ms: None,
        }];

        let mapping = frozen_snapshot_mapping(temporary.path(), &snapshots).unwrap();

        assert_eq!(mapping, vec![("career/profile.md".into(), "snapshot-0.txt".into())]);
        assert_eq!(std::fs::read(temporary.path().join("snapshot-0.txt")).unwrap(), b"Frozen CV");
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
        let opencode_executable = temp.path().join(if cfg!(windows) {
            "opencode.exe"
        } else {
            "opencode"
        });
        std::fs::create_dir(&sources).unwrap();
        std::fs::create_dir(&working).unwrap();
        let app = tauri::test::mock_builder()
            .manage(Store::new(
                temp.path().join("app"),
                temp.path().join("webview"),
            ))
            .manage(ActiveRuns::default())
            .manage(quality_reviews::PendingQualityReviews::default())
            .invoke_handler(tauri::generate_handler![
                load_config,
                save_config,
                run_diagnostics,
                run_opencode,
                snapshot_sources,
                preview_quality_review,
                confirm_quality_review,
                create_evaluation,
                persist_run,
                start_evaluation,
                cancel_active_evaluation,
                retry_evaluation,
                generate_documents,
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
        assert_eq!(
            call(
                "start_evaluation",
                json!({
                    "posting": "",
                    "paths": [],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:1",
                }),
            )
            .unwrap_err()["code"],
            "invalid"
        );
        assert_eq!(
            call(
                "retry_evaluation",
                json!({
                    "evaluationId": "missing",
                    "priorRunId": "missing",
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:2",
                }),
            )
            .unwrap_err()["code"],
            "configuration"
        );
        assert_eq!(
            call("load_evaluation", json!({ "evaluationId": "missing" }),).unwrap_err()["code"],
            "configuration"
        );
        assert_eq!(
            call(
                "preview_quality_review",
                json!({
                    "request": {
                        "evaluationId": "1",
                        "target": { "kind": "evaluation" },
                        "factuality": 5,
                        "evidenceSupport": 5,
                        "jobRelevance": 5,
                        "usability": 5,
                        "verdict": "ready",
                    },
                }),
            )
            .unwrap_err()["code"],
            "configuration"
        );
        assert_eq!(
            call(
                "confirm_quality_review",
                json!({ "previewId": "quality-review-1-1" }),
            )
            .unwrap_err()["code"],
            "not_found"
        );
        // With no saved configuration this cannot connect to any database.
        let checks = call("run_diagnostics", json!({})).unwrap();
        assert_eq!(checks[0]["status"], "missing");
        assert_eq!(checks[1]["id"], "opencode");
        assert!(checks[1]["message"].as_str().unwrap().contains("1.18.31"));
        assert_eq!(checks[2]["status"], "missing");
        assert_eq!(checks[3]["status"], "missing");
        assert!(checks[3]["message"]
            .as_str()
            .unwrap()
            .contains("automatically"));
        let config = json!({
            "repository": sources, "workingDirectory": working, "opencodeExecutable": opencode_executable, "dbHost": "127.0.0.1",
            "careerMaterialPaths": [sources.join("cv.md")], "dbPort": 5432, "dbName": "disposable",
            "dbUser": "test_user", "passwordEnv": ""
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
        let opencode_executable = temp.path().join(if cfg!(windows) {
            "opencode.exe"
        } else {
            "opencode"
        });
        std::fs::create_dir(&sources).unwrap();
        std::fs::create_dir(&working).unwrap();
        let source_bytes: &[u8] = b"frozen evidence";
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
            .manage(quality_reviews::PendingQualityReviews::default())
            .invoke_handler(tauri::generate_handler![
                load_config,
                save_config,
                run_diagnostics,
                run_opencode,
                snapshot_sources,
                preview_quality_review,
                confirm_quality_review,
                create_evaluation,
                persist_run,
                start_evaluation,
                cancel_active_evaluation,
                retry_evaluation,
                generate_documents,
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
            let config = json!({
                "repository": sources, "workingDirectory": working, "opencodeExecutable": opencode_executable,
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
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let evaluation = call(
                "start_evaluation",
                json!({
                    "posting": "Senior engineer posting",
                    "paths": [sources.join("cv.md")],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:7",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if evaluation["lifecycle"] != "accepted" {
                return Err(format!(
                    "expected accepted, got {}",
                    evaluation["lifecycle"]
                ));
            }
            if evaluation["acceptedReport"]["score"] != 100 {
                return Err("expected aggregated score 100".into());
            }
            if evaluation["runs"][0]["promptVersion"] != "evaluation.v2" {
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
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let documents = call(
                "generate_documents",
                json!({
                    "request": {
                        "evaluationId": evaluation["id"],
                        "kinds": ["cv", "cover_letter"],
                        "replaceExisting": false,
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
                json!({ "evaluationId": evaluation["id"] }),
            )
            .map_err(|error| error.to_string())?;
            if reloaded["acceptedReport"] != evaluation["acceptedReport"] {
                return Err("accepted report did not survive reload".into());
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
            let reloaded = call(
                "load_evaluation",
                json!({ "evaluationId": evaluation["id"] }),
            )
            .map_err(|error| error.to_string())?;
            if !reloaded["documents"].as_array().is_some_and(|documents| {
                documents.iter().any(|document| {
                    document["id"] == cv["id"] && document["content"] == "# Edited CV"
                })
            }) {
                return Err("generated document save did not persist".into());
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let second_accepted = call(
                "start_evaluation",
                json!({
                    "posting": "Second accepted posting",
                    "paths": [sources.join("cv.md")],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:12",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if second_accepted["lifecycle"] != "accepted" {
                return Err("second Evaluation was not accepted".into());
            }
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
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let retried = call(
                "retry_evaluation",
                json!({
                    "evaluationId": evaluation["id"],
                    "priorRunId": evaluation["runs"][0]["id"],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:9",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if retried["runs"].as_array().map_or(0, Vec::len) != 2
                || retried["runs"][1]["priorRunId"] != evaluation["runs"][0]["id"]
                || retried["snapshots"][0]["content"]
                    != json!([
                        102, 114, 111, 122, 101, 110, 32, 101, 118, 105, 100, 101, 110, 99, 101
                    ])
            {
                return Err("retry did not preserve the prior frozen inputs and link".into());
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "failure");
            let failed_retry = call(
                "retry_evaluation",
                json!({
                    "evaluationId": evaluation["id"],
                    "priorRunId": retried["runs"][1]["id"],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:10",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if failed_retry["lifecycle"] != "accepted"
                || failed_retry["runs"][2]["lifecycle"] != "failed"
                || failed_retry["acceptedReport"] != evaluation["acceptedReport"]
            {
                return Err("a failed retry erased the prior accepted report".into());
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "failure");
            let failed = call(
                "start_evaluation",
                json!({
                    "posting": "Another posting",
                    "paths": [sources.join("cv.md")],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:8",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if failed["lifecycle"] != "failed" || !failed["acceptedReport"].is_null() {
                return Err(format!("failure must persist without a report: {failed}"));
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "incomplete");
            let incomplete = call(
                "start_evaluation",
                json!({
                    "posting": "Incomplete posting",
                    "paths": [sources.join("cv.md")],
                    "timeoutMs": null,
                    "onEvent": "__CHANNEL__:11",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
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
        if !password_env.is_empty() {
            std::env::remove_var("JOBFINDER_TEST_DB_PASSWORD");
        }
        if let Err(error) = outcome {
            panic!("Evaluation E2E failed: {error}");
        }
        let _ = admin_db;
    }
}
