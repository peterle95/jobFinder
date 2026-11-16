use super::*;
use serde_json::{json, Value};
use tokio::sync::watch;

fn app(root: &std::path::Path) -> tauri::App<tauri::test::MockRuntime> {
    tauri::test::mock_builder()
        .manage(Store::new(root.join("app"), root.join("webview")))
        .manage(Session::default())
        .manage(ActiveOperations::default())
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            save_decision_key,
            run_diagnostics,
            start_evaluation,
            retry_evaluation,
            recalculate_evaluation,
            create_evaluation,
            persist_run,
            load_evaluation,
            list_evaluations,
            remember_qualification,
            list_remembered_qualifications,
            generate_documents,
            generate_documents_direct,
        ])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap()
}

pub(super) fn call(
    window: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    cmd: &str,
    body: Value,
) -> Result<Value, Value> {
    tauri::test::get_ipc_response(
        window,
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
}

pub(super) fn disk(
    root: &std::path::Path,
) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(disk(&path));
        } else {
            files.insert(path.clone(), std::fs::read(path).unwrap());
        }
    }
    files
}

#[test]
fn saved_provider_defaults_never_inherit_the_jev_recipient() {
    let root = tempfile::tempdir().unwrap();
    let config = setup::tests::fixture(root.path());
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    for (provider, endpoint) in [
        ("gemini", "https://generativelanguage.googleapis.com/v1beta/decisions"),
        ("jev", "https://api.typesafe.ai/v1/systemone"),
        ("clef-flash", "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-flash"),
        ("clef-omni", "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-omni"),
        ("laya", "https://api.laya.community/v1/systemone"),
        ("local", "http://127.0.0.1:8080/v1/systemone"),
    ] {
        for missing in [true, false] {
            let mut candidate = serde_json::to_value(&config).unwrap();
            candidate["decisionProvider"] = json!(provider);
            candidate["communityConsentEndpoint"] = json!(endpoint);
            if missing { candidate.as_object_mut().unwrap().remove("decisionEndpoint"); }
            else { candidate["decisionEndpoint"] = json!(""); }
            assert_eq!(call(&window, "save_config", json!({"config": candidate})).unwrap()["status"], "ready");
            let saved = call(&window, "load_config", json!({})).unwrap();
            assert_eq!(saved["config"]["decisionProvider"], provider);
            assert_eq!(saved["config"]["decisionEndpoint"], endpoint, "provider={provider}, missing={missing}");
        }
    }
}

#[test]
fn pre_refactor_configuration_preserves_selections_without_granting_community_consent() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
    for (provider, endpoint) in [
        (None, None),
        (
            Some("jev"),
            Some("https://jev.example/v1/systemone?tenant=legacy"),
        ),
        (
            Some("clef-flash"),
            Some("https://clef.example/v1/systemone"),
        ),
        (Some("clef-omni"), Some("https://omni.example/v1/systemone")),
        (
            Some("local"),
            Some("http://localhost:8080/v1/systemone?tenant=legacy"),
        ),
        (
            Some("custom"),
            Some("https://gateway.example/v1/systemone?api-version=2026"),
        ),
        (Some("laya"), Some("https://community.example/v1/systemone")),
    ] {
        let root = tempfile::tempdir().unwrap();
        let config = setup::tests::fixture(root.path());
        let app = app(root.path());
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let mut legacy = serde_json::to_value(&config).unwrap();
        let fields = legacy.as_object_mut().unwrap();
        fields.remove("communityConsentEndpoint");
        if let Some(provider) = provider {
            fields.insert("decisionProvider".into(), json!(provider));
            fields.insert("decisionEndpoint".into(), json!(endpoint.unwrap()));
            if provider == "laya" {
                fields.insert("communityConsentEndpoint".into(), json!(endpoint));
            }
        } else {
            // The original eight-key shape migrates its passwordless config once.
            for field in [
                "schemaVersion",
                "careerMaterialPaths",
                "decisionProvider",
                "decisionEndpoint",
            ] {
                fields.remove(field);
            }
            fields.insert("passwordEnv".into(), json!(""));
        }
        let path = root.path().join("app/config.json");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let bytes = serde_json::to_vec(&legacy).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let loaded = call(&window, "load_config", json!({})).unwrap();
        assert_eq!(loaded["diagnostic"]["status"], "ready");
        assert_eq!(loaded["config"]["schemaVersion"], 2);
        assert_eq!(
            loaded["config"]["decisionProvider"],
            provider.unwrap_or("gemini")
        );
        assert_eq!(
            loaded["config"]["decisionEndpoint"],
            endpoint.unwrap_or("https://generativelanguage.googleapis.com/v1beta/decisions")
        );
        for field in [
            "repository",
            "workingDirectory",
            "dbHost",
            "dbPort",
            "dbName",
            "dbUser",
        ] {
            assert_eq!(loaded["config"][field], legacy[field]);
        }
        assert!(loaded["config"].get("passwordEnv").is_none());
        if provider.is_none() {
            assert_eq!(
                std::fs::read(path.with_extension("json.bak")).unwrap(),
                bytes
            );
        } else {
            assert_eq!(
                std::fs::read(&path).unwrap(),
                bytes,
                "v2 compatibility does not rewrite saved settings"
            );
        }
        if provider == Some("laya") {
            for consent in [
                Value::Null,
                json!("https://old-community.example/v1/systemone"),
            ] {
                legacy["communityConsentEndpoint"] = consent;
                let bytes = serde_json::to_vec(&legacy).unwrap();
                std::fs::write(&path, &bytes).unwrap();
                let rejected = call(&window, "load_config", json!({})).unwrap();
                assert!(rejected["config"].is_null());
                assert_eq!(rejected["diagnostic"]["status"], "invalid");
                assert_eq!(rejected["diagnostic"]["message"], "Accept the community stored-data warning in Settings for this exact endpoint before checking or evaluating.");
                let checks = call(&window, "run_diagnostics", json!({})).unwrap();
                assert!(checks
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|check| check["id"] != "jev" && check["id"] != "laya"));
                assert_eq!(
                    call(
                        &window,
                        "start_evaluation",
                        json!({"posting": "Rust experience", "paths": [],
                    "timeout_ms": null, "on_event": "__CHANNEL__:1"})
                    )
                    .unwrap_err()["code"],
                    "configuration"
                );
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
            }
        }
    }
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
}

#[test]
fn credential_bearing_endpoint_urls_are_rejected_at_configuration_and_request_boundaries() {
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.decision_provider = "custom".into();
    config.decision_endpoint = "https://custom.example/v1/systemone".into();
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    let original = call(&window, "load_config", json!({})).unwrap()["config"].clone();
    for endpoint in [
        "https://user:private-url-credential@custom.example/v1/systemone",
        "https://custom.example/v1/systemone?token=private-url-credential",
        "https://custom.example/v1/systemone?api%5Ftoken=private-url-credential",
        "https://custom.example/v1/systemone?accessToken=private-url-credential",
        "https://custom.example/v1/systemone#token=private-url-credential",
    ] {
        config.decision_endpoint = endpoint.into();
        let rejected = call(&window, "save_config", json!({"config": config})).unwrap();
        assert_eq!(rejected["status"], "invalid");
        assert!(!rejected.to_string().contains("private-url-credential"));
        assert_eq!(
            call(&window, "load_config", json!({})).unwrap()["config"],
            original
        );
        tauri::async_runtime::block_on(async {
            let transport = jev::Transport::from_config(&config);
            assert_eq!(jev::diagnostic_for(&transport).await.status, "invalid");
            let (_sender, receiver) = watch::channel(false);
            let result = jev::evaluate_with_transport(
                &transport,
                "Rust experience",
                &[],
                &Default::default(),
                Some(100),
                receiver,
                |_| {},
                None,
            )
            .await;
            assert_eq!(result.outcome, "invalid_request");
            assert!(result.diagnostics.is_empty() && result.report.is_none());
        });
    }
}

#[test]
fn invalid_saved_recipient_does_not_fall_back_to_jev_readiness() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    let _credentials = jev::tests::clef_key_lock().lock().unwrap();
    secrets::set(secrets::JEV, "").unwrap();
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    config.decision_provider = "laya".into();
    config.decision_endpoint = "https://api.laya.community/v1/systemone".into();
    config.community_consent_endpoint = Some(config.decision_endpoint.clone());
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    config.decision_endpoint = "https://changed-community.example/v1/systemone".into();
    // Legacy/manual edits still cross the same load and request boundaries.
    std::fs::write(
        root.path().join("app/config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let checks = call(&window, "run_diagnostics", json!({})).unwrap();
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    assert!(
        checks
            .as_array()
            .unwrap()
            .iter()
            .all(|check| check["id"] != "jev"),
        "invalid saved selections must not trigger another Provider's check: {checks}"
    );
    assert!(checks
        .as_array()
        .unwrap()
        .iter()
        .any(|check| check["id"] == "configuration" && check["status"] == "invalid"));
    assert_eq!(call(&window, "start_evaluation", json!({
        "posting": "Rust experience", "paths": [], "timeout_ms": null, "on_event": "__CHANNEL__:1",
    })).unwrap_err()["code"], "configuration");
}

#[test]
fn custom_endpoint_routing_parameters_survive_save_readiness_and_evaluation() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    config.decision_provider = "custom".into();
    config.decision_endpoint =
        "https://gateway.example/v1/systemone?api-version=2026-01&tenant=example#route".into();
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    assert_eq!(
        call(&window, "load_config", json!({})).unwrap()["config"]["decisionEndpoint"],
        config.decision_endpoint
    );
    let (url, server) = tauri::async_runtime::block_on(jev::tests::provider_contract_fixture(
        "query-fixture-model",
    ));
    config.decision_endpoint = format!(
        "{}?api-version=2026-01&tenant=example#route",
        url.replace("127.0.0.1", "localhost")
    );
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    let checks = call(&window, "run_diagnostics", json!({})).unwrap();
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    assert_eq!(
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "decision-engine")
            .unwrap()["status"],
        "ready"
    );
    let result = call(&window, "start_evaluation", json!({
        "posting": "Rust systems experience", "paths": [], "timeout_ms": 1000, "on_event": "__CHANNEL__:1",
    })).unwrap();
    assert_eq!(result["lifecycle"], "accepted");
    assert_eq!(result["runs"][0]["endpoint"], config.decision_endpoint);
    assert_eq!(result["runs"][0]["model"], "query-fixture-model");
    let requests = tauri::async_runtime::block_on(server).unwrap();
    assert_eq!(requests.len(), 2);
    assert!(
        requests.iter().all(|request| request
            .starts_with("POST /v1/systemone?api-version=2026-01&tenant=example HTTP/1.1\r\n")),
        "routing queries must reach the same HTTP adapter; fragments stay off the wire"
    );
}

#[test]
fn configuration_readiness_and_evaluation_share_recipient_and_credentials() {
    // Isolate proxy/environment changes from the concurrent native suite.
    if std::env::var_os("JOBFINDER_PROVIDER_POLICY_CHILD").is_none() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "session_tests::configuration_readiness_and_evaluation_share_recipient_and_credentials", "--nocapture"])
            .env("JOBFINDER_PROVIDER_POLICY_CHILD", "1")
            .env("HTTP_PROXY", "http://127.0.0.1:9").env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("ALL_PROXY", "http://127.0.0.1:9").env("NO_PROXY", "")
            .env_remove("JOBFINDER_FAKE_JEV").env_remove("JEV_API").env_remove("CLEF_API")
            .env("JOBFINDER_FAKE_OPENCODE", "missing")
            .output().unwrap();
        assert!(
            child.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    let source = std::path::Path::new(&config.repository).join("cv.md");
    std::fs::write(&source, "PRIVATE_CAREER_MATERIALS Rust systems experience").unwrap();
    config.career_material_paths = vec![source.to_string_lossy().into_owned()];
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    for (provider, key) in [
        ("jev", "policy-jev-key"),
        ("clef-omni", "policy-cloudflare-key"),
    ] {
        assert_eq!(
            call(
                &window,
                "save_decision_key",
                json!({"provider": provider, "key": key})
            )
            .unwrap()["status"],
            "ready"
        );
    }
    for (provider, route, key) in [
        ("jev", "/v1/systemone", "policy-jev-key"),
        (
            "clef-flash",
            "/ai/run/@cf/cloudflare/clef-flash",
            "policy-cloudflare-key",
        ),
        (
            "clef-omni",
            "/ai/run/@cf/cloudflare/clef-omni",
            "policy-cloudflare-key",
        ),
        ("clef-flash", "/compatible/custom", "policy-cloudflare-key"),
        ("laya", "/v1/systemone", ""),
        ("local", "/v1/systemone", ""),
        ("custom", "/compatible/custom", ""),
    ] {
        let (url, server) = tauri::async_runtime::block_on(jev::tests::provider_contract_fixture(
            "actual-policy-model",
        ));
        let url = url.trim_end_matches("/v1/systemone");
        let endpoint = format!("{url}{route}").replace("127.0.0.1", "localhost");
        config.decision_provider = provider.into();
        config.decision_endpoint = endpoint.clone();
        config.community_consent_endpoint = if provider == "laya" {
            Some(endpoint.clone())
        } else {
            None
        };
        assert_eq!(
            call(&window, "save_config", json!({"config": config})).unwrap()["status"],
            "ready"
        );
        let loaded = call(&window, "load_config", json!({})).unwrap();
        assert_eq!(loaded["config"]["decisionEndpoint"], endpoint);
        let checks = call(&window, "run_diagnostics", json!({})).unwrap();
        let id = if provider == "custom" {
            "decision-engine"
        } else {
            provider
        };
        assert_eq!(
            checks
                .as_array()
                .unwrap()
                .iter()
                .find(|check| check["id"] == id)
                .unwrap()["status"],
            "ready",
            "{checks}"
        );
        let result = call(
            &window,
            "start_evaluation",
            json!({
                "posting": "Requirements:\nRust systems experience", "paths": [source],
                "timeout_ms": 5000, "on_event": "__CHANNEL__:1",
            }),
        )
        .unwrap();
        assert_eq!(result["lifecycle"], "accepted", "{provider}: {result}");
        assert_eq!(result["acceptedReport"]["score"], 100);
        assert_eq!(result["runs"][0]["provider"], provider);
        assert_eq!(result["runs"][0]["endpoint"], endpoint);
        assert_eq!(result["runs"][0]["model"], "actual-policy-model");
        assert_eq!(
            call(
                &window,
                "load_evaluation",
                json!({"evaluation_id": result["id"]})
            )
            .unwrap(),
            result
        );
        for secret in ["policy-jev-key", "policy-cloudflare-key"] {
            assert!(
                !loaded.to_string().contains(secret)
                    && !checks.to_string().contains(secret)
                    && !result.to_string().contains(secret)
            );
            for diagnostic in result["runs"][0]["diagnostics"].as_array().unwrap() {
                let bytes: Vec<u8> = serde_json::from_value(diagnostic["content"].clone()).unwrap();
                assert!(!String::from_utf8_lossy(&bytes).contains(secret));
            }
        }
        let requests = tauri::async_runtime::block_on(server).unwrap();
        assert_eq!(
            requests.len(),
            3,
            "readiness, classification and matching must all use the selected recipient"
        );
        for (index, request) in requests.iter().enumerate() {
            assert!(request.starts_with(&format!("POST {route} ")));
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            if key.is_empty() {
                assert!(!headers.to_lowercase().contains("authorization:"));
            } else {
                assert!(headers
                    .to_lowercase()
                    .contains(&format!("authorization: bearer {key}")));
            }
            assert!(!body.contains("policy-jev-key") && !body.contains("policy-cloudflare-key"));
            let sent: Value = serde_json::from_str(body).unwrap();
            let expected_model = if route.ends_with("/clef-flash") {
                "clef-flash"
            } else if route.ends_with("/clef-omni") {
                "clef-omni"
            } else {
                "jev-latest"
            };
            assert_eq!(sent["model"], expected_model);
            if index == 0 {
                assert_eq!(sent["state"], "connection check");
                assert!(
                    !body.contains("PRIVATE_CAREER_MATERIALS") && !body.contains("Rust systems")
                );
            }
        }
        assert!(
            requests[2].contains("PRIVATE_CAREER_MATERIALS"),
            "Evaluation must use the selected snapshots"
        );
    }
}

#[test]
fn direct_documents_need_no_evaluation_database_or_decision_engine() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    let source = std::path::Path::new(&config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    config.career_material_paths = vec![source.to_string_lossy().into_owned()];
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    let before = disk(root.path());
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
    std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
    let kinds = [vec!["cv"], vec!["cover_letter"], vec!["cv", "cover_letter"]];
    let results = kinds
        .iter()
        .map(|kinds| {
            call(
                &window,
                "generate_documents_direct",
                json!({"request": {
                    "posting": "Seeking a Rust developer", "paths": [source], "kinds": kinds, "generator": "opencode",
                }}),
            )
        })
        .collect::<Vec<_>>();
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    for (result, kinds) in results.into_iter().zip(kinds) {
        let documents = result.unwrap();
        assert_eq!(documents.as_array().unwrap().len(), kinds.len());
        for kind in kinds {
            assert!(documents
                .as_array()
                .unwrap()
                .iter()
                .any(|document| document["kind"] == kind
                    && !document["content"].as_str().unwrap().is_empty()));
        }
    }
    assert_eq!(
        disk(root.path()),
        before,
        "drafts must not change sources or persist history"
    );
    assert!(
        app.state::<ActiveOperations>().begin().is_ok(),
        "generation must release the active slot"
    );
}

#[test]
fn document_command_rejections_do_not_claim_existing_content() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let request = json!({"request": {"evaluationId": "1", "kinds": ["cv"], "replaceExisting": false, "generator": "opencode"}});
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let unavailable = call(&window, "generate_documents", request.clone()).unwrap_err();
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
    let configuration = call(&window, "generate_documents", request.clone()).unwrap_err();
    let invalid = call(
        &window,
        "generate_documents",
        json!({"request": {
            "evaluationId": "1", "kinds": [], "replaceExisting": false, "generator": "opencode",
        }}),
    )
    .unwrap_err();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    let active = app.state::<ActiveOperations>();
    let operation = active.begin().unwrap();
    let conflict = call(&window, "generate_documents", request).unwrap_err();
    assert!(
        active.begin().is_err(),
        "a rejected request must not release another operation's slot"
    );
    drop(operation);
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    for (error, code) in [
        (unavailable, "opencode_unavailable"),
        (configuration, "configuration"),
        (invalid, "invalid"),
        (conflict, "conflict"),
    ] {
        assert_eq!(error["code"], code);
        assert!(!error["message"]
            .as_str()
            .unwrap()
            .contains("Choose Replace"));
    }
}

#[test]
fn quota_failed_evaluation_retries_frozen_inputs_on_same_or_switched_provider() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    config.decision_provider = setup::DECISION_PROVIDER_CLEF.into();
    config.decision_endpoint = setup::DECISION_ENDPOINT_CLEF.into();
    let source = std::path::Path::new(&config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    config.career_material_paths = vec![source.to_string_lossy().into_owned()];
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    std::env::set_var("JOBFINDER_FAKE_JEV", "quota_exhausted");
    let failed = call(
        &window,
        "start_evaluation",
        json!({
            "posting": "Requirements:\nRust systems experience", "paths": [source],
            "timeout_ms": null, "on_event": "__CHANNEL__:1",
        }),
    )
    .unwrap();
    assert_eq!(failed["lifecycle"], "failed");
    assert!(failed["acceptedReport"].is_null());
    assert_eq!(failed["runs"][0]["provider"], "clef-flash");
    std::fs::write(&source, "Changed source: no Rust experience").unwrap();
    std::env::set_var("JOBFINDER_FAKE_JEV", "success");
    let recovered = call(
        &window,
        "retry_evaluation",
        json!({
            "evaluation_id": failed["id"], "prior_run_id": failed["runs"][0]["id"],
            "timeout_ms": null, "on_event": "__CHANNEL__:2",
        }),
    )
    .unwrap();
    assert_eq!(recovered["acceptedReport"]["score"], 100);
    assert_eq!(recovered["runs"][1]["provider"], "clef-flash");
    assert_eq!(recovered["runs"][1]["priorRunId"], failed["runs"][0]["id"]);
    config.decision_provider = setup::DECISION_PROVIDER_JEV.into();
    config.decision_endpoint = setup::DECISION_ENDPOINT_JEV.into();
    assert_eq!(
        call(&window, "save_config", json!({"config": config})).unwrap()["status"],
        "ready"
    );
    let switched = call(
        &window,
        "retry_evaluation",
        json!({
            "evaluation_id": failed["id"], "prior_run_id": failed["runs"][0]["id"],
            "timeout_ms": null, "on_event": "__CHANNEL__:3",
        }),
    )
    .unwrap();
    for evaluation in [&recovered, &switched] {
        for field in ["id", "posting", "snapshots"] {
            assert_eq!(evaluation[field], failed[field], "retry changed {field}");
        }
        assert_eq!(evaluation["runs"][0], failed["runs"][0]);
    }
    assert_eq!(switched["runs"][2]["provider"], "jev");
    assert_eq!(
        switched["runs"][2]["endpoint"],
        setup::DECISION_ENDPOINT_JEV
    );
    assert_eq!(switched["runs"][2]["lifecycle"], "completed");
    assert_eq!(switched["runs"][2]["priorRunId"], failed["runs"][0]["id"]);
    assert_eq!(switched["acceptedReport"], recovered["acceptedReport"]);
    let mut previous = switched;
    for (provider, endpoint) in [
        (setup::DECISION_PROVIDER_LAYA, setup::DECISION_ENDPOINT_LAYA),
        (
            setup::DECISION_PROVIDER_LOCAL,
            setup::DECISION_ENDPOINT_LOCAL,
        ),
    ] {
        config.decision_provider = provider.into();
        config.decision_endpoint = endpoint.into();
        config.community_consent_endpoint = if provider == setup::DECISION_PROVIDER_LAYA {
            Some(endpoint.into())
        } else {
            None
        };
        if provider == setup::DECISION_PROVIDER_LOCAL {
            let replacement = source.with_file_name("replacement-cv.md");
            std::fs::write(
                &replacement,
                "No relevant experience in current Career Materials",
            )
            .unwrap();
            config.career_material_paths = vec![replacement.to_string_lossy().into_owned()];
        }
        assert_eq!(
            call(&window, "save_config", json!({"config": config})).unwrap()["status"],
            "ready"
        );
        if provider == setup::DECISION_PROVIDER_LOCAL {
            std::fs::remove_file(&source).unwrap();
        }
        let retried = call(
            &window,
            "retry_evaluation",
            json!({
                "evaluation_id": failed["id"], "prior_run_id": failed["runs"][0]["id"],
                "timeout_ms": null, "on_event": "__CHANNEL__:4",
            }),
        )
        .unwrap();
        for field in ["id", "posting", "snapshots", "acceptedReport"] {
            assert_eq!(
                retried[field], previous[field],
                "historical retry changed {field}"
            );
        }
        let old_runs = previous["runs"].as_array().unwrap();
        let runs = retried["runs"].as_array().unwrap();
        assert_eq!(&runs[..old_runs.len()], old_runs.as_slice());
        let latest = runs.last().unwrap();
        assert_eq!(latest["provider"], provider);
        assert_eq!(latest["endpoint"], endpoint);
        assert_eq!(latest["priorRunId"], failed["runs"][0]["id"]);
        assert_eq!(latest["lifecycle"], "completed");
        assert_eq!(latest["model"], "fake-jev");
        assert!(latest["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| {
                diagnostic["kind"] == provider
                    && !diagnostic["content"].as_array().unwrap().is_empty()
            }));
        assert_eq!(
            call(
                &window,
                "load_evaluation",
                json!({"evaluation_id": failed["id"]})
            )
            .unwrap(),
            retried
        );
        previous = retried;
    }
    std::env::remove_var("JOBFINDER_FAKE_JEV");
}

#[test]
fn session_commands_recalculate_without_writes_or_memory_and_disappear_on_restart() {
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    let root = tempfile::tempdir().unwrap();
    let sources = root.path().join("sources");
    let working = root.path().join("working");
    std::fs::create_dir(&sources).unwrap();
    std::fs::create_dir(&working).unwrap();
    let source = sources.join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let second_window = tauri::WebviewWindowBuilder::new(&app, "second", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "list_evaluations", json!({})).unwrap(),
        json!([])
    );
    assert_eq!(
        call(
            &window,
            "save_config",
            json!({"config": {
                "schemaVersion": 2, "repository": sources, "workingDirectory": working,
                "careerMaterialPaths": [source], "dbHost": "127.0.0.1", "dbPort": 1,
                "dbName": "session_commands_test", "dbUser": "session_commands_test",
            }})
        )
        .unwrap()["status"],
        "ready"
    );
    let before = disk(root.path());
    secrets::set(secrets::JEV, "").unwrap();
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let checks = call(&window, "run_diagnostics", json!({})).unwrap();
    for id in ["gemini", "postgres", "opencode"] {
        assert_eq!(
            checks
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .unwrap()["status"],
            "missing"
        );
    }
    let submit = json!({ "posting": "Requirements:\nRust systems experience", "paths": [source], "timeout_ms": null, "on_event": "__CHANNEL__:1" });
    let blocked = call(&window, "start_evaluation", submit.clone()).unwrap();
    assert_eq!(blocked["lifecycle"], "failed");
    assert!(blocked["acceptedReport"].is_null());
    assert!(blocked["reportRunId"].is_null());
    assert_eq!(blocked["runs"][0]["lifecycle"], "failed");
    assert_eq!(
        call(
            &second_window,
            "load_evaluation",
            json!({"evaluation_id": blocked["id"]})
        )
        .unwrap(),
        blocked
    );
    assert_eq!(
        call(&window, "list_evaluations", json!({})).unwrap(),
        json!([])
    );

    // No source chunks gives a genuine Unknown Criterion through the engine's normal report builder.
    std::env::set_var("JOBFINDER_FAKE_JEV", "success");
    let mut unknown_submit = submit.clone();
    unknown_submit["paths"] = json!([]);
    let original = call(&window, "start_evaluation", unknown_submit.clone()).unwrap();
    assert_eq!(original["lifecycle"], "accepted");
    assert_eq!(original["acceptedReport"]["score"], 0);
    assert_eq!(
        call(
            &second_window,
            "load_evaluation",
            json!({"evaluation_id": original["id"]})
        )
        .unwrap(),
        original
    );
    let invalid = call(&window, "recalculate_evaluation", json!({
        "evaluation_id": original["id"], "prior_run_id": original["reportRunId"],
        "confirmations": [{"criterionIndex": 0, "verdict": "have"}, {"criterionIndex": 1, "verdict": "have_not"}],
    })).unwrap_err();
    assert_eq!(invalid["code"], "invalid");
    assert_eq!(
        call(
            &second_window,
            "load_evaluation",
            json!({"evaluation_id": original["id"]})
        )
        .unwrap(),
        original
    );
    let mut prior = original["reportRunId"].clone();
    let mut previous = original.clone();
    for (verdict, score) in [("partially_have", 50), ("have", 100)] {
        let recalculated = call(
            &window,
            "recalculate_evaluation",
            json!({
                "evaluation_id": original["id"], "prior_run_id": prior,
                "confirmations": [{"criterionIndex": 0, "verdict": verdict}],
            }),
        )
        .unwrap();
        assert_ne!(recalculated["reportRunId"], prior);
        assert_eq!(recalculated["acceptedReport"]["score"], score);
        let runs = recalculated["runs"].as_array().unwrap();
        let previous_runs = previous["runs"].as_array().unwrap();
        assert_eq!(runs.len(), previous_runs.len() + 1);
        assert_eq!(&runs[..previous_runs.len()], previous_runs.as_slice());
        for field in ["posting", "snapshots", "createdAt"] {
            assert_eq!(recalculated[field], original[field]);
        }
        let run = runs.last().unwrap();
        assert_eq!(run["id"], recalculated["reportRunId"]);
        assert_eq!(run["effort"], "user-confirmation");
        let confirmations: Vec<u8> =
            serde_json::from_value(run["diagnostics"][0]["content"].clone()).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&confirmations).unwrap(),
            json!([{"criterionIndex": 0, "verdict": verdict}])
        );
        assert_eq!(
            recalculated["acceptedReport"]["criteria"][0]["qualification"]["source"],
            "confirmed_by_you"
        );
        assert_eq!(
            call(
                &second_window,
                "load_evaluation",
                json!({"evaluation_id": original["id"]})
            )
            .unwrap(),
            recalculated
        );
        assert_eq!(
            call(&window, "list_remembered_qualifications", json!({})).unwrap(),
            json!([])
        );
        assert_eq!(
            recalculated["runs"].as_array().unwrap().last().unwrap()["priorRunId"],
            prior
        );
        prior = recalculated["reportRunId"].clone();
        previous = recalculated;
    }
    assert_eq!(
        call(
            &window,
            "recalculate_evaluation",
            json!({
                "evaluation_id": original["id"], "prior_run_id": original["reportRunId"],
                "confirmations": [{"criterionIndex": 0, "verdict": "have_not"}],
            })
        )
        .unwrap_err()["code"],
        "conflict"
    );
    assert_eq!(
        call(
            &second_window,
            "load_evaluation",
            json!({"evaluation_id": original["id"]})
        )
        .unwrap(),
        previous
    );
    assert_eq!(
        call(
            &window,
            "remember_qualification",
            json!({"statement": "Rust systems experience", "verdict": "have"})
        )
        .unwrap_err()["code"],
        "missing"
    );
    assert_eq!(
        call(&window, "list_remembered_qualifications", json!({})).unwrap(),
        json!([])
    );
    let another = call(&window, "start_evaluation", unknown_submit).unwrap();
    assert_eq!(another["acceptedReport"]["score"], 0);
    assert!(another["acceptedReport"]["criteria"][0]["qualification"].is_null());
    assert!(another["acceptedReport"]["criteria"][0]["suggestion"].is_null());
    let negative = call(
        &window,
        "recalculate_evaluation",
        json!({
            "evaluation_id": another["id"], "prior_run_id": another["reportRunId"],
            "confirmations": [{"criterionIndex": 0, "verdict": "have_not"}],
        }),
    )
    .unwrap();
    assert_ne!(negative["reportRunId"], another["reportRunId"]);
    assert_eq!(negative["acceptedReport"]["score"], 0);
    assert_eq!(negative["runs"][0], another["runs"][0]);
    assert_eq!(
        negative["acceptedReport"]["criteria"][0]["status"],
        "misses"
    );
    assert_eq!(call(&window, "retry_evaluation", json!({
        "evaluation_id": another["id"], "prior_run_id": original["reportRunId"], "timeout_ms": null, "on_event": "__CHANNEL__:2",
    })).unwrap_err()["code"], "conflict");

    let accepted = call(&window, "start_evaluation", submit.clone()).unwrap();
    assert!(command_store::is_session_id(
        accepted["id"].as_str().unwrap()
    ));
    assert_eq!(accepted["posting"], submit["posting"]);
    assert_eq!(accepted["lifecycle"], "accepted");
    assert_eq!(accepted["reportRunId"], accepted["runs"][0]["id"]);
    assert_eq!(accepted["runs"][0]["lifecycle"], "completed");
    assert_eq!(
        accepted["snapshots"][0]["content"],
        json!(b"Rust systems experience")
    );
    assert_eq!(accepted["acceptedReport"]["score"], 100);
    assert_eq!(accepted["acceptedReport"]["criteria"][0]["weight"], 100);
    assert_eq!(accepted["acceptedReport"]["criteria"][0]["status"], "meets");
    assert_eq!(
        accepted["acceptedReport"]["criteria"][0]["evidence"][0]["source"],
        accepted["snapshots"][0]["sourcePath"]
    );
    assert_eq!(
        accepted["acceptedReport"]["criteria"][0]["evidence"][0]["excerpt"],
        "Rust systems experience"
    );
    for (mode, expected) in [
        ("missing", "opencode_unavailable"),
        ("success", "session_only"),
    ] {
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        assert_eq!(call(&window, "generate_documents", json!({"request": {
            "evaluationId": accepted["id"], "kinds": ["cv", "cover_letter"], "replaceExisting": false, "generator": "opencode",
        }})).unwrap_err()["code"], expected);
    }
    assert_eq!(
        disk(root.path()),
        before,
        "submission must not write Evaluation data"
    );

    // A user edit must not change sealed inputs or redirect the accepted report to a retry.
    std::fs::write(&source, "").unwrap();
    let before_retry = disk(root.path());
    let retried = call(&window, "retry_evaluation", json!({
        "evaluation_id": accepted["id"], "prior_run_id": accepted["reportRunId"], "timeout_ms": null, "on_event": "__CHANNEL__:3",
    })).unwrap();
    for field in ["posting", "snapshots", "acceptedReport", "reportRunId"] {
        assert_eq!(retried[field], accepted[field], "retry changed {field}");
    }
    assert_eq!(retried["runs"][0], accepted["runs"][0]);
    assert_eq!(retried["runs"][1]["lifecycle"], "completed");
    assert_eq!(retried["runs"][1]["priorRunId"], accepted["reportRunId"]);
    assert_ne!(retried["runs"][1]["id"], accepted["reportRunId"]);
    let decisions = |run: &Value| {
        run["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| (d["kind"].clone(), d["content"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        decisions(&retried["runs"][1]),
        decisions(&accepted["runs"][0])
    );
    std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
    let failed_retry = call(&window, "retry_evaluation", json!({
        "evaluation_id": accepted["id"], "prior_run_id": retried["runs"][1]["id"], "timeout_ms": null, "on_event": "__CHANNEL__:4",
    })).unwrap();
    assert_eq!(failed_retry["acceptedReport"], accepted["acceptedReport"]);
    assert_eq!(failed_retry["reportRunId"], accepted["reportRunId"]);
    assert_eq!(failed_retry["snapshots"], accepted["snapshots"]);
    assert_eq!(failed_retry["runs"][2]["lifecycle"], "failed");
    assert_eq!(
        call(
            &second_window,
            "load_evaluation",
            json!({"evaluation_id": accepted["id"]})
        )
        .unwrap(),
        failed_retry
    );
    assert_eq!(
        call(&window, "list_evaluations", json!({})).unwrap(),
        json!([])
    );
    let outage = call(&window, "start_evaluation", submit).unwrap();
    assert_eq!(outage["lifecycle"], "failed");
    assert!(outage["acceptedReport"].is_null());
    assert!(outage["reportRunId"].is_null());
    assert_eq!(outage["runs"][0]["lifecycle"], "failed");
    assert_eq!(
        call(
            &second_window,
            "load_evaluation",
            json!({"evaluation_id": outage["id"]})
        )
        .unwrap(),
        outage
    );
    assert_eq!(
        disk(root.path()),
        before_retry,
        "fallback commands must not write any Evaluation data"
    );
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    drop(second_window);
    drop(window);
    drop(app);

    let restarted = self::app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&restarted, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        call(&window, "list_evaluations", json!({})).unwrap(),
        json!([])
    );
    assert_eq!(
        call(&window, "list_remembered_qualifications", json!({})).unwrap(),
        json!([])
    );
    assert_eq!(
        call(
            &window,
            "load_evaluation",
            json!({"evaluation_id": original["id"]})
        )
        .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        call(
            &window,
            "load_evaluation",
            json!({"evaluation_id": accepted["id"]})
        )
        .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        call(
            &window,
            "recalculate_evaluation",
            json!({
                "evaluation_id": original["id"], "prior_run_id": prior,
                "confirmations": [{"criterionIndex": 0, "verdict": "have_not"}],
            })
        )
        .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        disk(root.path()),
        before_retry,
        "restart must not persist session data"
    );
    for failed in [&blocked, &outage] {
        assert_eq!(
            call(
                &window,
                "load_evaluation",
                json!({"evaluation_id": failed["id"]})
            )
            .unwrap_err()["code"],
            "not_found"
        );
    }
}
