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
}
