#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod opencode;
mod setup;
mod sources;
mod storage;

use setup::{Config, Diagnostic, Loaded, Store};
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
async fn run_diagnostics(store: tauri::State<'_, Store>) -> Result<Vec<Diagnostic>, ()> {
    let loaded = store.load();
    let (opencode, postgres, migrations) = tokio::join!(
        opencode::diagnostic(),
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

#[tauri::command]
async fn start_evaluation(
    posting: String,
    paths: Vec<String>,
    timeout_ms: Option<u64>,
    on_event: Channel<opencode::RunEvent>,
    store: tauri::State<'_, Store>,
) -> Result<storage::Evaluation, storage::StorageError> {
    storage::validate_submission(&posting, paths.len())?;
    let config = store.load().config.ok_or(storage::StorageError {
        code: "configuration",
        message: "Save a valid source boundary before starting an Evaluation.",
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
            return Err(error);
        }
    };
    // Freeze captured bytes under the writable working directory so the model
    // reads sealed inputs, never live source paths. Best-effort cleanup.
    let frozen = frozen_dir(&config.working_directory, &evaluation.id);
    let mut mapping = Vec::with_capacity(evaluation.snapshots.len());
    let mut frozen_ok = true;
    if std::fs::create_dir_all(&frozen).is_err() {
        frozen_ok = false;
    } else {
        for (position, snapshot) in evaluation.snapshots.iter().enumerate() {
            let relative = format!("snapshot-{position}.bin");
            if std::fs::write(frozen.join(&relative), &snapshot.content).is_err() {
                frozen_ok = false;
                break;
            }
            mapping.push((snapshot.source_path.clone(), relative));
        }
    }
    if !frozen_ok {
        let _ = std::fs::remove_dir_all(&frozen);
        pool.close().await;
        return Err(storage::StorageError {
            code: "unavailable",
            message: "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.",
        });
    }
    let frozen_display = frozen.to_string_lossy().into_owned();
    let prompt = opencode::evaluation_prompt(&posting, &frozen_display, &mapping);
    let identities = mapping
        .iter()
        .map(|(original, _)| original.clone())
        .collect::<Vec<_>>();
    let output = match opencode::run_trusted(
        &config,
        &prompt,
        timeout_ms,
        identities.clone(),
        |event| {
            let _ = on_event.send(event);
        },
    )
    .await
    {
        Ok(output) => output,
        Err(_) => {
            let _ = std::fs::remove_dir_all(&frozen);
            pool.close().await;
            return Err(storage::StorageError {
                code: "invalid",
                message: "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying.",
            });
        }
    };
    let _ = std::fs::remove_dir_all(&frozen);
    let mut run_lifecycle = output.lifecycle.to_string();
    let mut evaluation_lifecycle = match run_lifecycle.as_str() {
        "completed" => "accepted",
        "failed" => "failed",
        _ => "incomplete",
    };
    // Host-side acceptance: schema, provenance, and protected-characteristic
    // exclusion, with product-owned score/recommendation recomputed from the
    // Criterion statuses. Anything else fails closed with no accepted report.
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
    }
    let persisted = storage::append_run_and_set_evaluation(
        &pool,
        storage::PersistRunRequest {
            evaluation_id: evaluation.id.clone(),
            prior_run_id: None,
            prompt,
            prompt_version: opencode::EVALUATION_PROMPT_VERSION.into(),
            contract_version: opencode::CONTRACT_VERSION.into(),
            model: output.resolved_model.clone().unwrap_or("unresolved".into()),
            effort: output.effort.clone().unwrap_or("unresolved".into()),
            lifecycle: run_lifecycle,
            diagnostics: output
                .diagnostics
                .iter()
                .map(|diagnostic| storage::DiagnosticInput {
                    kind: diagnostic.stream.to_string(),
                    content: diagnostic.content.clone(),
                })
                .collect(),
        },
        evaluation_lifecycle,
        report,
    )
    .await;
    if let Err(error) = persisted {
        pool.close().await;
        return Err(error);
    }
    let loaded = storage::load_evaluation(&pool, &evaluation.id).await;
    pool.close().await;
    loaded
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
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            run_diagnostics,
            run_opencode,
            snapshot_sources,
            create_evaluation,
            persist_run,
            start_evaluation,
            load_evaluation,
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
            .invoke_handler(tauri::generate_handler![
                load_config,
                save_config,
                run_diagnostics,
                run_opencode,
                snapshot_sources,
                create_evaluation,
                persist_run,
                start_evaluation,
                load_evaluation,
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
        assert!(checks[1]["message"].as_str().unwrap().contains("1.18.30"));
        assert_eq!(checks[2]["status"], "missing");
        assert_eq!(checks[3]["status"], "missing");
        assert!(checks[3]["message"]
            .as_str()
            .unwrap()
            .contains("automatically"));
        let config = json!({
            "repository": sources, "workingDirectory": working, "dbHost": "127.0.0.1",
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
        std::fs::create_dir(&sources).unwrap();
        std::fs::create_dir(&working).unwrap();
        std::fs::write(sources.join("cv.md"), b"frozen evidence").unwrap();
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
            .invoke_handler(tauri::generate_handler![
                load_config,
                save_config,
                run_diagnostics,
                run_opencode,
                snapshot_sources,
                create_evaluation,
                persist_run,
                start_evaluation,
                load_evaluation,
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
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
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
            if evaluation["runs"][0]["promptVersion"] != "evaluation.v1" {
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
            // Frozen provenance: mutating the live file must not change the
            // stored snapshot or accepted Evidence identity.
            std::fs::write(sources.join("cv.md"), b"changed after capture")
                .map_err(|error| error.to_string())?;
            let reloaded = call(
                "load_evaluation",
                json!({ "evaluation_id": evaluation["id"] }),
            )
            .map_err(|error| error.to_string())?;
            if reloaded["snapshots"][0]["content"] == json!([99, 104, 97, 110, 103, 101, 100]) {
                return Err("stored snapshot followed the live file".into());
            }
            if reloaded["acceptedReport"] != evaluation["acceptedReport"] {
                return Err("accepted report did not survive reload".into());
            }
            std::env::set_var("JOBFINDER_FAKE_OPENCODE", "failure");
            let failed = call(
                "start_evaluation",
                json!({
                    "posting": "Another posting",
                    "paths": [sources.join("cv.md")],
                    "timeout_ms": null,
                    "on_event": "__CHANNEL__:8",
                }),
            )
            .map_err(|error| error.to_string())?;
            std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
            if failed["lifecycle"] != "failed" || !failed["acceptedReport"].is_null() {
                return Err(format!("failure must persist without a report: {failed}"));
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
