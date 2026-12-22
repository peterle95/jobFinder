#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod active_operation;
mod command_store;
mod company;
mod company_site;
mod development;
mod documents;
mod evaluation;
mod evaluation_run;
mod feedback;
mod frozen_documents;
mod jev;
mod opencode;
#[cfg(test)]
mod operation_tests;
mod provider;
mod secrets;
#[cfg(test)]
mod session_tests;
mod setup;
mod sources;
mod storage;

use active_operation::ActiveOperations;
use command_store::{CommandStore, Session};
use setup::{Config, Diagnostic, Loaded, Store};
#[cfg(test)]
use std::sync::Mutex;
use tauri::ipc::Channel;
use tauri::Manager;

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
    save_decision_key("jev".into(), key)
}

#[tauri::command]
fn save_decision_key(provider: String, key: String) -> Diagnostic {
    provider::save_key(&provider, &key)
}

#[tauri::command]
async fn provision_database(
    user: String,
    password: String,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<Diagnostic, ()> {
    let Some(config) = store.load().config else {
        return Ok(Diagnostic {
            id: "postgres",
            status: "missing",
            message:
                "Save the repository and career-material paths before provisioning PostgreSQL.",
        });
    };
    let result = setup::provision(&config, &user, &password).await;
    if result.status == "ready" {
        session.discard();
    }
    Ok(result)
}

#[tauri::command]
async fn run_diagnostics(
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<Vec<Diagnostic>, ()> {
    let loaded = store.load();
    // Invalid or unavailable saved settings must not check a fallback recipient.
    let transport = loaded.config.as_ref().map(jev::Transport::from_config);
    let (opencode, postgres, migrations, engine) = tokio::join!(
        opencode::diagnostic(),
        setup::postgres(loaded.config.as_ref()),
        async {
            let migrations = setup::migrations(loaded.config.as_ref()).await;
            // Discard at the connection check, not after a potentially slow engine check.
            if migrations.status == "ready" {
                session.discard();
            }
            migrations
        },
        async {
            match transport {
                Some(transport) => jev::diagnostic_for(&transport).await,
                None => Diagnostic { id: "decision-engine", status: loaded.diagnostic.status,
                    message: "Save valid selected-Provider settings before checking the decision engine. No fallback Provider was contacted." },
            }
        }
    );
    Ok(vec![
        loaded.diagnostic,
        opencode,
        postgres,
        migrations,
        engine,
    ])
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

async fn configured_pool(
    store: &Store,
    session: &Session,
) -> Result<sqlx::PgPool, storage::StorageError> {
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
async fn list_remembered_qualifications(
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<Vec<storage::RememberedQualification>, storage::StorageError> {
    if store.load().config.is_none() {
        return Ok(vec![]);
    }
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.remembered().await;
    backend.close().await;
    result
}

#[tauri::command]
async fn delete_remembered_qualification(
    statement: String,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<(), storage::StorageError> {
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
    let snapshots = sources::snapshot_evaluation(&config, paths).map_err(|error| storage::StorageError {
        code: error.code,
        message: "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no Evaluation was stored.",
    })?;
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend
        .create(storage::CreateEvaluationRequest {
            posting,
            prepared_paragraphs: sources::prepared_paragraphs(&config).into_snapshot(),
            snapshots: snapshots.into_iter().map(Into::into).collect(),
        })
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

fn validate_timeout(timeout_ms: Option<u64>) -> Result<(), storage::StorageError> {
    if timeout_ms == Some(0) {
        return Err(storage::StorageError {
            code: "invalid",
            message: "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying.",
        });
    }
    Ok(())
}

// Preserve the Evaluation desk's snake_case IPC arguments explicitly.
#[tauri::command(rename_all = "snake_case")]
async fn start_evaluation(
    posting: String,
    paths: Vec<String>,
    timeout_ms: Option<u64>,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
    active_runs: tauri::State<'_, ActiveOperations>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    storage::validate_submission(&posting, paths.len())?;
    validate_timeout(timeout_ms)?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid source boundary before starting an Evaluation.",
    })?;
    let operation = active_runs.begin()?;
    let snapshots = sources::snapshot_evaluation(&config, paths).map_err(|error| storage::StorageError {
        code: error.code,
        message: "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no Evaluation was stored.",
    })?;
    let backend = CommandStore::resolve(&store, &session).await?;
    let created = backend
        .create(storage::CreateEvaluationRequest {
            posting: posting.clone(),
            prepared_paragraphs: sources::prepared_paragraphs(&config).into_snapshot(),
            snapshots: snapshots.into_iter().map(Into::into).collect(),
        })
        .await;
    let evaluation = match created {
        Ok(evaluation) => evaluation,
        Err(error) => {
            backend.close().await;
            return Err(error);
        }
    };
    let loaded = evaluation_run::execute(
        &backend, &config, evaluation, None, timeout_ms, on_event, &operation,
    )
    .await;
    backend.close().await;
    loaded
}

#[tauri::command]
fn cancel_active_evaluation(
    active_runs: tauri::State<'_, ActiveOperations>,
) -> Result<(), storage::StorageError> {
    if active_runs.cancel() {
        Ok(())
    } else {
        Err(storage::StorageError {
            code: "not_found",
            message: "No active operation is available to cancel.",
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
    active_runs: tauri::State<'_, ActiveOperations>,
    session: tauri::State<'_, Session>,
) -> Result<storage::Evaluation, storage::StorageError> {
    validate_timeout(timeout_ms)?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before retrying an Evaluation.",
    })?;
    let operation = active_runs.begin()?;
    let backend = CommandStore::resolve(&store, &session).await?;
    let evaluation = match backend.load(&evaluation_id).await {
        Ok(evaluation) => evaluation,
        Err(error) => {
            backend.close().await;
            return Err(error);
        }
    };
    if !evaluation.runs.iter().any(|run| run.id == prior_run_id) {
        backend.close().await;
        return Err(storage::StorageError {
            code: "conflict",
            message: "The prior Run does not belong to this Evaluation. Reload the Evaluation and retry with one of its Runs.",
        });
    }
    if evaluation
        .runs
        .iter()
        .any(|run| run.id == prior_run_id && run.purpose != "evaluation")
    {
        backend.close().await;
        return Err(storage::StorageError {
            code: "conflict",
            message: "Document-generation Runs cannot be retried as Evaluations. Choose an Evaluation Run or generate documents again.",
        });
    }
    let result = evaluation_run::execute(
        &backend,
        &config,
        evaluation,
        Some(prior_run_id),
        timeout_ms,
        on_event,
        &operation,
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
    let result = backend
        .recalculate(&evaluation_id, &prior_run_id, &confirmations)
        .await;
    backend.close().await;
    result
}

#[tauri::command]
async fn document_language_options(
    posting: String,
    evaluation_id: Option<String>,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<documents::language::LanguageOptions, storage::StorageError> {
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before generating documents.",
    })?;
    if let Some(id) = evaluation_id {
        let backend = CommandStore::resolve(&store, &session).await?;
        let evaluation = backend.load(&id).await;
        backend.close().await;
        let evaluation = evaluation?;
        let snapshots: Vec<_> = evaluation
            .snapshots
            .iter()
            .map(|snapshot| (snapshot.source_path.as_str(), snapshot.content.as_slice()))
            .collect();
        Ok(documents::language::language_options(
            &config,
            &evaluation.posting,
            documents::CvSource::Frozen(&snapshots),
        ))
    } else {
        storage::validate_submission(&posting, 0)?;
        Ok(documents::language::language_options(
            &config,
            &posting,
            documents::CvSource::Current,
        ))
    }
}

#[tauri::command]
async fn generate_documents(
    request: storage::GenerateDocumentsRequest,
    model: Option<String>,
    catalog: tauri::State<'_, opencode::catalog::Catalog>,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
    active_runs: tauri::State<'_, ActiveOperations>,
) -> Result<Vec<storage::GeneratedDocument>, storage::StorageError> {
    catalog.check(model.as_deref())?;
    let loaded = store.load();
    let generator =
        frozen_documents::Generator::resolve(request.generator.as_deref(), loaded.config.as_ref())?;
    generator.check_readiness().await?;
    if command_store::is_session_id(&request.evaluation_id) {
        return Err(storage::StorageError { code: "session_only", message: "Connect Postgres and start a new Evaluation to save Generated Documents. Session work is not migrated." });
    }
    let (_, kinds) = storage::validate_generate_documents_request(&request)?;
    let company = storage::validate_company_context(request.company.as_ref())?;
    let config = loaded.config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before generating documents.",
    })?;
    let operation = active_runs.begin()?;
    let pool = configured_pool(&store, &session).await?;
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
        let report_run_id = evaluation.report_run_id.as_deref().ok_or(storage::StorageError {
            code: "conflict",
            message: "The accepted report's producing Run is unavailable. Reload local history and choose an accepted Evaluation with its producing Run.",
        })?;
        if !request.replace_existing
            && storage::generated_documents_exist(&pool, &request.evaluation_id, &kinds).await?
        {
            return Err(storage::StorageError {
                code: "document_exists",
                message: "Existing generated content is protected. Choose Replace to explicitly replace it, or keep the saved edits.",
            });
        }
        let generation = frozen_documents::execute(&config, generator, frozen_documents::Origin::Evaluation {
            posting: &evaluation.posting, report: accepted_report, snapshots: &evaluation.snapshots,
            prepared_paragraphs: evaluation.prepared_paragraphs.as_deref(),
        }, &kinds, company.as_ref(), request.short_form, request.document_language,
            &feedback::preferences(&store, &kinds)?, model.as_deref(), &operation).await?;
        storage::persist_generation(
            &pool,
            &request.evaluation_id,
            report_run_id,
            accepted_report,
            generation,
            request.replace_existing,
        )
        .await
    }
    .await;
    pool.close().await;
    result
}

#[tauri::command]
async fn generate_documents_direct(
    request: storage::DirectDocumentsRequest,
    model: Option<String>,
    catalog: tauri::State<'_, opencode::catalog::Catalog>,
    store: tauri::State<'_, Store>,
    active_runs: tauri::State<'_, ActiveOperations>,
) -> Result<storage::DirectDocuments, storage::StorageError> {
    catalog.check(model.as_deref())?;
    let loaded = store.load();
    let generator =
        frozen_documents::Generator::resolve(request.generator.as_deref(), loaded.config.as_ref())?;
    generator.check_readiness().await?;
    let kinds = storage::validate_direct_documents_request(&request)?;
    let company = storage::validate_company_context(request.company.as_ref())?;
    let config = loaded.config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid local configuration before generating documents.",
    })?;
    // The built-in generator reads the Primary CV set in Settings itself.
    let snapshots = match generator {
        frozen_documents::Generator::Algorithm => Vec::new(),
        frozen_documents::Generator::OpenCode => sources::snapshot(
            &config,
            &request.paths.into_iter().map(std::path::PathBuf::from).collect::<Vec<_>>(),
        ).map_err(|error| storage::StorageError {
            code: error.code,
            message: "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no documents were generated.",
        })?,
    };
    let operation = active_runs.begin()?;
    let attempt = frozen_documents::execute(
        &config,
        generator,
        frozen_documents::Origin::Direct {
            posting: &request.posting,
            snapshots: &snapshots,
        },
        &kinds,
        company.as_ref(),
        request.short_form,
        request.document_language,
        &feedback::preferences(&store, &kinds)?,
        model.as_deref(),
        &operation,
    )
    .await?;
    let explanation = frozen_documents::explanation(&attempt);
    Ok(storage::DirectDocuments {
        documents: attempt.result?,
        explanation,
    })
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
    search: Option<String>,
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<Vec<storage::EvaluationHistory>, storage::StorageError> {
    if store.load().config.is_none() {
        return Ok(vec![]);
    }
    let backend = CommandStore::resolve(&store, &session).await?;
    let result = backend.list(search.as_deref().unwrap_or("")).await;
    backend.close().await;
    result
}

#[tauri::command]
async fn clear_evaluations(
    store: tauri::State<'_, Store>,
    session: tauri::State<'_, Session>,
) -> Result<(), storage::StorageError> {
    let pool = configured_pool(&store, &session).await?;
    let result = storage::clear_evaluations(&pool).await;
    pool.close().await;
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

/// Suggests company details from the posting text. Pure: no storage, no
/// network, and it does not take the operation slot.
#[tauri::command]
fn suggest_company_context(posting: String) -> Result<company::Suggestion, storage::StorageError> {
    storage::validate_submission(&posting, 0)?;
    Ok(company::from_posting(&posting))
}

/// Reads a short company description from the public website the user named
/// and confirmed with a button. It takes the operation slot, so Cancel ends
/// it like any other run; nothing is stored or cached.
#[tauri::command]
async fn fetch_company_description(
    url: String,
    active_runs: tauri::State<'_, ActiveOperations>,
) -> Result<company_site::Found, storage::StorageError> {
    let operation = active_runs.begin()?;
    company_site::fetch_until_cancelled(
        &company_site::Policy::production(),
        &url,
        operation.cancellation(),
    )
    .await
    .map_err(Into::into)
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
            app.manage(ActiveOperations::default());
            app.manage(opencode::catalog::Catalog::default());
            app.manage(Session::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            save_jev_key,
            save_decision_key,
            provision_database,
            run_diagnostics,
            run_opencode,
            opencode::catalog::opencode_models,
            snapshot_sources,
            create_evaluation,
            persist_run,
            start_evaluation,
            cancel_active_evaluation,
            retry_evaluation,
            recalculate_evaluation,
            document_language_options,
            generate_documents,
            generate_documents_direct,
            save_generated_document,
            feedback::apply_document_feedback,
            feedback::feedback_history,
            feedback::feedback_status,
            feedback::configure_development_harness,
            feedback::update_writing_preference,
            load_evaluation,
            list_evaluations,
            delete_evaluation,
            clear_evaluations,
            remember_qualification,
            list_remembered_qualifications,
            delete_remembered_qualification,
            suggest_company_context,
            fetch_company_description
        ])
        .run(tauri::generate_context!())
        .expect("Unable to start jobFinder desktop runtime");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    static ENGINE_ENV: Mutex<()> = Mutex::new(());

    /// Serialises the tests that set the process-wide engine fakes. The lock
    /// guards no data, only the environment variables each holder sets for
    /// itself, so a test that panicked while holding it leaves nothing to
    /// distrust except the variables it may not have removed. Those are reset
    /// to the unset baseline here instead of failing every later test.
    pub(super) fn engine_env() -> std::sync::MutexGuard<'static, ()> {
        ENGINE_ENV.lock().unwrap_or_else(|poisoned| {
            for key in [
                "JOBFINDER_FAKE_JEV",
                "JOBFINDER_FAKE_OPENCODE",
                "JOBFINDER_TEST_DB_PASSWORD",
            ] {
                std::env::remove_var(key);
            }
            ENGINE_ENV.clear_poison();
            poisoned.into_inner()
        })
    }

    #[test]
    fn a_panic_holding_the_engine_environment_does_not_fail_later_tests() {
        let panicked = std::thread::spawn(|| {
            let _environment = engine_env();
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "left-behind");
            panic!("deliberate panic while holding the engine environment");
        })
        .join();
        assert!(panicked.is_err());
        let _environment = engine_env();
        // Another test may have taken the lock in between; it then recovered
        // and set its own value, so only the stale value is ruled out.
        assert_ne!(
            std::env::var("JOBFINDER_FAKE_OPENCODE").ok().as_deref(),
            Some("left-behind")
        );
    }

    #[test]
    fn jev_key_validation_matches_windows_credential_capacity() {
        assert_eq!(save_jev_key("x".repeat(1281)).status, "invalid");
        assert_eq!(save_jev_key("\u{1f512}".repeat(641)).status, "invalid");
        assert_eq!(save_jev_key("key\nvalue".into()).status, "invalid");
        assert_eq!(save_jev_key("   ".into()).status, "invalid");
    }

    #[test]
    fn cancellation_handoff_discards_a_late_accepted_output() {
        let active = ActiveOperations::default();
        let operation = active.begin().unwrap();
        assert!(active.cancel());
        let output = operation.accept_output(opencode::RunOutput {
            contract_version: opencode::CONTRACT_VERSION,
            lifecycle: "completed",
            outcome: "completed",
            exit_code: Some(0),
            resolved_model: Some("provider/model".into()),
            effort: Some("high".into()),
            report: Some(json!({ "late": true })),
            documents: None,
            diagnostics: Vec::new(),
        });
        assert_eq!(
            (output.lifecycle, output.outcome),
            ("cancelled", "cancelled")
        );
        assert!(output.report.is_none());
    }

    #[test]
    fn suggest_company_context_command_validates_the_posting_and_needs_no_setup() {
        // No Store, Session or operation slot is managed: the command must not
        // need any of them.
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![suggest_company_context])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let suggestion = session_tests::call(
            &window,
            "suggest_company_context",
            json!({ "posting": "Data Engineer at Contoso\n\nAbout us:\nWe build analytics for retailers." }),
        )
        .unwrap();
        assert_eq!(
            suggestion,
            json!({
                "name": "Contoso",
                "role": "Data Engineer",
                "focus": "builds analytics for retailers",
                "sourceText": "We build analytics for retailers.",
                "germanSection": false,
                "websiteCandidates": []
            })
        );
        for posting in [String::from("  \n"), "x".repeat(1024 * 1024 + 1)] {
            let error = session_tests::call(
                &window,
                "suggest_company_context",
                json!({ "posting": posting }),
            )
            .unwrap_err();
            assert_eq!(error["code"], "invalid");
        }
    }

    #[test]
    fn fetch_company_description_refuses_before_any_request_and_needs_the_slot() {
        // Every case here fails before resolving a name, so no test touches
        // the network.
        let app = tauri::test::mock_builder()
            .manage(ActiveOperations::default())
            .invoke_handler(tauri::generate_handler![fetch_company_description])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        for (url, code) in [
            ("https://localhost", "company_url_refused"),
            ("https://192.168.1.1", "company_url_refused"),
            ("https://intranet", "company_url_refused"),
            ("http://acme.com:8080/", "company_url_refused"),
            ("", "company_url_invalid"),
        ] {
            let error =
                session_tests::call(&window, "fetch_company_description", json!({ "url": url }))
                    .unwrap_err();
            assert_eq!(error["code"], code, "{url}");
        }
        let active = app.state::<ActiveOperations>();
        let _running = active.begin().unwrap();
        let error = session_tests::call(
            &window,
            "fetch_company_description",
            json!({ "url": "https://localhost" }),
        )
        .unwrap_err();
        assert_eq!(error["code"], "conflict");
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
            .manage(ActiveOperations::default())
            .manage(opencode::catalog::Catalog::default())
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
                generate_documents_direct,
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
            "dbUser": "test_user", "decisionProvider": "jev",
            "decisionEndpoint": "https://api.typesafe.ai/v1/systemone"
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
    // Hold across awaits: serializes the process-wide engine env; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn start_evaluation_accepts_a_validated_report_and_freezes_snapshots() {
        let _environment = engine_env();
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
            .manage(ActiveOperations::default())
            .manage(opencode::catalog::Catalog::default())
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
            if call("save_config", json!({"config": fallback_config})).map_err(|e| e.to_string())?
                ["status"]
                != "ready"
            {
                return Err("fallback setup was not ready".into());
            }
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let session_evaluation = call(
                "start_evaluation",
                json!({
                    "posting": "Rust systems experience", "paths": [sources.join("cv.md")],
                    "timeout_ms": null, "on_event": "__CHANNEL__:20",
                }),
            )
            .map_err(|e| e.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if !session_evaluation["id"]
                .as_str()
                .is_some_and(command_store::is_session_id)
            {
                return Err("expected a session Evaluation before connecting Postgres".into());
            }
            // Include a failed Run in the work abandoned on upgrade.
            secrets::set(secrets::JEV, "").unwrap();
            let session_failure = call(
                "start_evaluation",
                json!({
                    "posting": "Rust systems experience", "paths": [sources.join("cv.md")],
                    "timeout_ms": null, "on_event": "__CHANNEL__:21",
                }),
            )
            .map_err(|e| e.to_string())?;
            if session_failure["runs"][0]["lifecycle"] != "failed"
                || !session_failure["acceptedReport"].is_null()
            {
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
            if !checks
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == "migrations" && c["status"] == "ready")
            {
                return Err("Postgres diagnostics must connect the store".into());
            }
            if call("list_evaluations", json!({})).map_err(|e| e.to_string())? != json!([])
                || !call(
                    "load_evaluation",
                    json!({"evaluation_id": session_evaluation["id"]}),
                )
                .is_err_and(|e| e["code"] == "not_found")
            {
                return Err(
                    "connecting Postgres must discard session work without migrating history"
                        .into(),
                );
            }
            if !call("load_evaluation", json!({"evaluation_id": session_failure["id"]})).is_err_and(|e| e["code"] == "not_found")
                || !call("recalculate_evaluation", json!({
                    "evaluation_id": session_evaluation["id"], "prior_run_id": session_evaluation["reportRunId"],
                    "confirmations": [{"criterionIndex": 0, "verdict": "have"}],
                })).is_err_and(|e| e["code"] == "not_found") {
                return Err("discarded session Runs must not be loadable or recalculable".into());
            }
            // Switching back cannot resurrect discarded session data or migrate it into history.
            if call("save_config", json!({"config": fallback_config})).map_err(|e| e.to_string())?
                ["status"]
                != "ready"
                || !call(
                    "load_evaluation",
                    json!({"evaluation_id": session_evaluation["id"]}),
                )
                .is_err_and(|e| e["code"] == "not_found")
                || call("save_config", json!({"config": config})).map_err(|e| e.to_string())?
                    ["status"]
                    != "ready"
            {
                return Err(
                    "discarded session work must stay unavailable after disconnecting Postgres"
                        .into(),
                );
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
            if evaluation["runs"][0]["promptVersion"] != evaluation::PROMPT_VERSION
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
            for kinds in [
                json!(["cv"]),
                json!(["cover_letter"]),
                json!(["cv", "cover_letter"]),
            ] {
                let unavailable = call("generate_documents", json!({"request": {"evaluationId": evaluation["id"], "kinds": kinds, "replaceExisting": false, "generator": "opencode"}})).unwrap_err();
                if unavailable["code"] != "opencode_unavailable"
                    || unavailable["message"] != "OpenCode test adapter."
                {
                    return Err(
                        "missing OpenCode did not return clean document-only guidance".into(),
                    );
                }
            }
            if call(
                "load_evaluation",
                json!({"evaluation_id": evaluation["id"]}),
            )
            .map_err(|e| e.to_string())?
                != evaluation
            {
                return Err(
                    "blocked generation changed the accepted Evaluation or produced a document"
                        .into(),
                );
            }
            if std::fs::read_dir(&working)
                .map_err(|e| e.to_string())?
                .next()
                .is_some()
            {
                return Err("blocked generation left files in the working directory".into());
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            let documents = call(
                "generate_documents",
                json!({
                    "request": {
                        "evaluationId": evaluation["id"],
                        "kinds": ["cv", "cover_letter"],
                        "replaceExisting": false,
                        "generator": "opencode",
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
            for field in [
                "posting",
                "snapshots",
                "lifecycle",
                "acceptedReport",
                "reportRunId",
            ] {
                if reloaded[field] != evaluation[field] {
                    return Err(format!("document generation changed Evaluation {field}"));
                }
            }
            if reloaded["documents"].as_array().map_or(0, Vec::len) != 2 {
                return Err("generated documents did not survive reload".into());
            }
            let generation = &reloaded["runs"][1];
            if reloaded["runs"].as_array().map_or(0, Vec::len) != 2
                || generation["purpose"] != "document_generation"
                || generation["priorRunId"] != evaluation["reportRunId"]
                || generation["model"] != "fake-model"
                || generation["provider"] != "opencode"
                || generation["endpoint"] != "unknown"
                || !generation["stageTimings"].is_object()
                || documents
                    .iter()
                    .any(|document| document["generationRunId"] != generation["id"])
                || reloaded["runs"][0] != evaluation["runs"][0]
            {
                return Err(
                    "generated documents did not retain coherent generation provenance".into(),
                );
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
            if saved["content"] != "# Edited CV"
                || saved["generatedContent"] != cv["generatedContent"]
                || saved["generationRunId"] != generation["id"]
            {
                return Err("generated document save did not return edited content".into());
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
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
            for kinds in [json!(["cv"]), json!(["cv", "cover_letter"])] {
                let protected = call(
                    "generate_documents",
                    json!({"request": {
                        "evaluationId": evaluation["id"], "kinds": kinds, "replaceExisting": false, "generator": "opencode",
                    }}),
                )
                .unwrap_err();
                if protected["code"] != "document_exists" {
                    return Err("only existing generated content may offer replacement".into());
                }
            }
            let missing_owner = call("generate_documents", json!({"request": {
                "evaluationId": "9223372036854775807", "kinds": ["cv"], "replaceExisting": false, "generator": "opencode",
            }})).unwrap_err();
            if missing_owner["code"] != "not_found" {
                return Err("a missing Evaluation must not authorize replacement".into());
            }
            let unaccepted = call(
                "create_evaluation",
                json!({
                    "posting": "Unaccepted posting", "paths": [sources.join("cv.md")],
                }),
            )
            .map_err(|error| error.to_string())?;
            let no_report = call(
                "generate_documents",
                json!({"request": {
                    "evaluationId": unaccepted["id"], "kinds": ["cv"], "replaceExisting": false, "generator": "opencode",
                }}),
            )
            .unwrap_err();
            if no_report["code"] != "conflict" {
                return Err(
                    "an unaccepted Evaluation must retain a non-replacement conflict".into(),
                );
            }
            if call(
                "load_evaluation",
                json!({"evaluation_id": evaluation["id"]}),
            )
            .map_err(|e| e.to_string())?
                != reloaded
            {
                return Err(
                    "rejected generation changed existing documents or their Evaluation".into(),
                );
            }
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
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
            if retried["runs"].as_array().map_or(0, Vec::len) != 3
                || retried["runs"][2]["purpose"] != "evaluation"
                || retried["runs"][2]["priorRunId"] != evaluation["runs"][0]["id"]
                || retried["runs"][1] != *generation
                || retried["documents"] != reloaded["documents"]
                || retried["reportRunId"] != evaluation["reportRunId"]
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
                    "prior_run_id": retried["runs"][2]["id"],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:10",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if failed_retry["lifecycle"] != "accepted"
                || failed_retry["runs"][3]["lifecycle"] != "failed"
                || failed_retry["runs"][3]["priorRunId"] != retried["runs"][2]["id"]
                || failed_retry["runs"][1] != *generation
                || failed_retry["acceptedReport"] != evaluation["acceptedReport"]
            {
                return Err("a failed retry erased the prior accepted report".into());
            }
            // Switching Provider keeps the frozen posting and snapshots: the
            // retry runs under the current transport and stamps the newRun
            // with the switched Provider.
            let mut switched = config.clone();
            switched["decisionProvider"] = json!("clef-flash");
            switched["decisionEndpoint"] = json!(setup::DECISION_ENDPOINT_CLEF);
            assert_eq!(
                call("save_config", json!({ "config": switched })).unwrap()["status"],
                "ready"
            );
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let switched_retry = call(
                "retry_evaluation",
                json!({
                    "evaluation_id": evaluation["id"],
                    "prior_run_id": failed_retry["runs"][3]["id"],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:14",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if switched_retry["posting"] != evaluation["posting"]
                || switched_retry["snapshots"] != evaluation["snapshots"]
                || switched_retry["runs"][4]["provider"] != "clef-flash"
                || switched_retry["runs"][4]["priorRunId"] != failed_retry["runs"][3]["id"]
                || switched_retry["runs"][1] != *generation
            {
                return Err("switching Provider did not preserve frozen inputs for retry".into());
            }
            let older = call(
                "create_evaluation",
                json!({
                    "posting": "Requirements:\nRust systems\nBenefits:\nFree lunch",
                    "paths": [sources.join("cv.md")],
                }),
            )
            .map_err(|error| error.to_string())?;
            let prior = call(
                "persist_run",
                json!({ "request": {
                    "evaluationId": older["id"], "priorRunId": null, "prompt": "Older run",
                    "promptVersion": "evaluation.jev.v1", "contractVersion": "jobfinder.jev.v1",
                    "model": "fake-jev", "effort": "structured-decision", "lifecycle": "failed",
                }}),
            )
            .map_err(|error| error.to_string())?;
            std::env::set_var("JOBFINDER_FAKE_JEV", "success");
            let upgraded = call(
                "retry_evaluation",
                json!({
                    "evaluation_id": older["id"], "prior_run_id": prior["id"],
                    "timeout_ms": null, "on_event": "__CHANNEL__:13",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_JEV");
            if upgraded["runs"][0]["promptVersion"] != "evaluation.jev.v1"
                || upgraded["runs"][1]["promptVersion"] != evaluation::PROMPT_VERSION
                || upgraded["runs"][1]["priorRunId"] != prior["id"]
                || upgraded["acceptedReport"]["criteria"]
                    .as_array()
                    .map_or(0, Vec::len)
                    != 1
                || upgraded["acceptedReport"]["criteria"][0]["title"] != "Rust systems"
            {
                return Err("retry of an older Run did not use the current filter".into());
            }
            let mut failures = Vec::new();
            for mode in [None, Some("failure")] {
                if let Some(mode) = mode {
                    std::env::set_var("JOBFINDER_FAKE_JEV", mode);
                } else {
                    std::env::remove_var("JOBFINDER_FAKE_JEV");
                }
                let failed = call(
                    "start_evaluation",
                    json!({
                        "posting": "Rust systems experience", "paths": [sources.join("cv.md")],
                        "timeout_ms": null, "on_event": "__CHANNEL__:8",
                    }),
                )
                .map_err(|e| e.to_string())?;
                if failed["lifecycle"] != "failed"
                    || !failed["acceptedReport"].is_null()
                    || !failed["reportRunId"].is_null()
                    || failed["runs"][0]["lifecycle"] != "failed"
                    || failed["runs"][0]["diagnostics"]
                        .as_array()
                        .is_none_or(Vec::is_empty)
                {
                    return Err(format!(
                        "engine failure must retain a failed Run without a report: {mode:?}"
                    ));
                }
                failures.push(failed);
            }
            // A fresh application has no Session data or shared pool: failures must come from Postgres.
            let restarted = tauri::test::mock_builder()
                .manage(Store::new(
                    temp.path().join("app"),
                    temp.path().join("webview"),
                ))
                .manage(Session::default())
                .invoke_handler(tauri::generate_handler![load_evaluation, list_evaluations])
                .build(tauri::test::mock_context(tauri::test::noop_assets()))
                .unwrap();
            let restarted_window =
                tauri::WebviewWindowBuilder::new(&restarted, "main", Default::default())
                    .build()
                    .unwrap();
            let history = session_tests::call(&restarted_window, "list_evaluations", json!({}))
                .map_err(|e| e.to_string())?;
            for failed in failures {
                let loaded = session_tests::call(
                    &restarted_window,
                    "load_evaluation",
                    json!({"evaluation_id": failed["id"]}),
                )
                .map_err(|e| e.to_string())?;
                if loaded != failed
                    || !history.as_array().unwrap().iter().any(|row| {
                        row["id"] == failed["id"]
                            && row["lifecycle"] == "failed"
                            && row["score"].is_null()
                    })
                {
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
