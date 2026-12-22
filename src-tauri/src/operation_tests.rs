//! Native IPC scenarios. Gates schedule real commands; they do not replace execution or storage.
use super::*;
use serde_json::{json, Value};
use std::{sync::mpsc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    OutputReady,
    Accepting,
}

struct Pause {
    directory: String,
    phase: Phase,
    entered: mpsc::Sender<()>,
    resume: tokio::sync::oneshot::Receiver<()>,
}

static PAUSES: Mutex<Vec<Pause>> = Mutex::new(Vec::new());

pub(super) async fn pause(config: &Config, phase: Phase) {
    let pause = {
        let mut pauses = PAUSES.lock().unwrap();
        pauses
            .iter()
            .position(|p| p.directory == config.working_directory && p.phase == phase)
            .map(|index| pauses.remove(index))
    };
    if let Some(pause) = pause {
        let _ = pause.entered.send(());
        let _ = pause.resume.await;
    }
}

struct Gate {
    entered: mpsc::Receiver<()>,
    resume: Option<tokio::sync::oneshot::Sender<()>>,
    directory: String,
    phase: Phase,
}

impl Gate {
    fn new(config: &Config, phase: Phase) -> Self {
        let (entered, receiver) = mpsc::channel();
        let (resume, wait) = tokio::sync::oneshot::channel();
        PAUSES.lock().unwrap().push(Pause {
            directory: config.working_directory.clone(),
            phase,
            entered,
            resume: wait,
        });
        Self {
            entered: receiver,
            resume: Some(resume),
            directory: config.working_directory.clone(),
            phase,
        }
    }

    fn wait(&self) {
        self.entered
            .recv_timeout(Duration::from_secs(15))
            .expect("command did not reach the lifecycle gate");
    }

    fn open(mut self) {
        self.resume.take().unwrap().send(()).unwrap();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        PAUSES
            .lock()
            .unwrap()
            .retain(|p| p.directory != self.directory || p.phase != self.phase);
        // Dropping the sender also unblocks a command when an assertion fails.
    }
}

#[derive(Clone, Default)]
struct Events(std::sync::Arc<Mutex<Vec<Value>>>);

fn app(root: &std::path::Path) -> tauri::App<tauri::test::MockRuntime> {
    let events = Events::default();
    let captured = events.clone();
    tauri::test::mock_builder()
        .channel_interceptor(move |_, _, _, body| {
            if let tauri::ipc::InvokeResponseBody::Json(body) = body {
                captured
                    .0
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str(body).unwrap());
            }
            true
        })
        .manage(events)
        .manage(Store::new(root.join("app"), root.join("webview")))
        .manage(Session::default())
        .manage(ActiveOperations::default())
        .manage(opencode::catalog::Catalog::default())
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            run_diagnostics,
            opencode::catalog::opencode_models,
            start_evaluation,
            retry_evaluation,
            cancel_active_evaluation,
            recalculate_evaluation,
            create_evaluation,
            persist_run,
            load_evaluation,
            list_evaluations,
            remember_qualification,
            list_remembered_qualifications,
            document_language_options,
            generate_documents,
            generate_documents_direct,
            save_generated_document,
            feedback::apply_document_feedback,
            feedback::feedback_history,
            feedback::feedback_status,
            feedback::configure_development_harness,
            feedback::update_writing_preference,
        ])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap()
}

struct Fixture {
    _environment: std::sync::MutexGuard<'static, ()>,
    _root: tempfile::TempDir,
    config: Config,
    app: tauri::App<tauri::test::MockRuntime>,
    window: tauri::WebviewWindow<tauri::test::MockRuntime>,
}

impl Fixture {
    fn new() -> Self {
        let environment = tests::engine_env();
        std::env::set_var("JOBFINDER_FAKE_JEV", "success");
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        let root = tempfile::tempdir().unwrap();
        let mut config = setup::tests::fixture(root.path());
        config.db_port = 1;
        let app = app(root.path());
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let fixture = Self {
            _environment: environment,
            _root: root,
            config,
            app,
            window,
        };
        fixture.save_config();
        fixture
    }

    fn call(&self, command: &str, body: Value) -> Result<Value, Value> {
        session_tests::call(&self.window, command, body)
    }

    fn save_config(&self) {
        assert_eq!(
            self.call("save_config", json!({"config": self.config}))
                .unwrap()["status"],
            "ready"
        );
    }

    fn take_events(&self) -> Vec<Value> {
        std::mem::take(&mut *self.app.state::<Events>().0.lock().unwrap())
    }

    fn cancel_after_output(&self, command: &'static str, request: Value) -> Value {
        let gate = Gate::new(&self.config, Phase::OutputReady);
        let operation = pending(&self.window, command, request);
        gate.wait();
        self.call("cancel_active_evaluation", json!({})).unwrap();
        gate.open();
        operation.join().unwrap().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::env::remove_var("JOBFINDER_FAKE_JEV");
        std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    }
}

struct TestDatabase {
    admin: sqlx::PgPool,
    pool: sqlx::PgPool,
    name: String,
}

impl TestDatabase {
    fn new(fixture: &mut Fixture) -> Option<Self> {
        let database = Self::unmigrated(fixture)?;
        let pool = tauri::async_runtime::block_on(storage::connect(&fixture.config)).unwrap();
        tauri::async_runtime::block_on(pool.close());
        Some(database)
    }

    fn unmigrated(fixture: &mut Fixture) -> Option<Self> {
        let Ok(admin_url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; PostgreSQL operation IPC scenarios were not run.");
            return None;
        };
        let parsed = url::Url::parse(&admin_url).expect("invalid test admin URL");
        assert!(
            matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
            "test database must be local"
        );
        let name = format!(
            "jobfinder_operation_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let admin = tauri::async_runtime::block_on(async {
            let options: sqlx::postgres::PgConnectOptions =
                admin_url.parse().expect("invalid test admin URL");
            let admin = sqlx::postgres::PgPoolOptions::new()
                .max_connections(2)
                .connect_with(options)
                .await
                .unwrap();
            sqlx::query(&format!("CREATE DATABASE \"{name}\""))
                .execute(&admin)
                .await
                .unwrap();
            admin
        });
        fixture.config.db_host = parsed.host_str().unwrap().trim_matches(['[', ']']).into();
        fixture.config.db_port = parsed.port().unwrap_or(5432);
        fixture.config.db_user = parsed.username().into();
        fixture.config.db_name = name.clone();
        // This is the existing in-memory credential stand-in, never the user's OS store.
        secrets::set(
            &secrets::database(&fixture.config),
            parsed.password().unwrap_or(""),
        )
        .unwrap();
        fixture.save_config();
        let pool = tauri::async_runtime::block_on(
            sqlx::postgres::PgPoolOptions::new()
                .max_connections(5)
                .connect_with(setup::postgres_options(&fixture.config).unwrap()),
        )
        .unwrap();
        Some(Self { admin, pool, name })
    }

    fn sql(&self, query: &str) {
        tauri::async_runtime::block_on(sqlx::raw_sql(query).execute(&self.pool)).unwrap();
    }

    fn wait_for_blocked_write(&self) {
        self.wait_for_blocked_writes(1);
    }

    fn wait_for_blocked_writes(&self, count: i64) {
        // Observe only the fixture's scheduling, not product data. Content assertions use IPC.
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let blocked: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'")
                        .fetch_one(&self.pool).await.unwrap();
                    if blocked >= count { break; }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }).await.expect("command did not reach the locked storage write");
        });
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        tauri::async_runtime::block_on(async {
            self.pool.close().await;
            sqlx::query(&format!("DROP DATABASE \"{}\" WITH (FORCE)", self.name))
                .execute(&self.admin)
                .await
                .unwrap();
            self.admin.close().await;
        });
    }
}

fn retry(evaluation: &Value) -> Value {
    json!({"evaluation_id": evaluation["id"], "prior_run_id": evaluation["reportRunId"],
        "timeout_ms": null, "on_event": "__CHANNEL__:2"})
}

fn generate(evaluation: &Value, replace: bool) -> Value {
    json!({"request": {"evaluationId": evaluation["id"], "kinds": ["cv"], "replaceExisting": replace, "generator": "opencode"}})
}

fn submit() -> Value {
    json!({"posting": "Requirements:\nRust systems experience", "paths": [],
        "timeout_ms": null, "on_event": "__CHANNEL__:1"})
}

fn assert_terminal_record(
    fixture: &Fixture,
    result: &Value,
    lifecycle: &str,
    outcome: &str,
) -> Value {
    let events = fixture.take_events();
    assert_eq!(events.first().unwrap()["type"], "started");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "finished")
            .count(),
        1
    );
    let terminal = events.last().unwrap();
    assert_eq!(terminal["type"], "finished");
    assert_eq!(terminal["contractVersion"], evaluation::CONTRACT_VERSION);
    assert_eq!(terminal["lifecycle"], lifecycle);
    assert_eq!(terminal["outcome"], outcome);
    let run = result["runs"].as_array().unwrap().last().unwrap();
    assert_eq!(run["lifecycle"], lifecycle);
    assert_eq!(
        run["model"],
        terminal["resolvedModel"].as_str().unwrap_or("unresolved")
    );
    assert_eq!(
        run["effort"],
        terminal["effort"].as_str().unwrap_or("unresolved")
    );
    assert_eq!(run["promptVersion"], evaluation::PROMPT_VERSION);
    assert_eq!(run["contractVersion"], evaluation::CONTRACT_VERSION);
    assert!(run["startedAt"].is_string() && run["finishedAt"].is_string());
    assert!(!run["diagnostics"].as_array().unwrap().is_empty());
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": result["id"]}))
            .unwrap(),
        *result
    );
    terminal.clone()
}

fn terminal_outcomes(fixture: &Fixture) {
    let mut accepted = Value::Null;
    for (mode, posting, lifecycle, outcome) in [
        (
            "success",
            "Requirements:\nRust systems experience",
            "completed",
            "completed",
        ),
        (
            "success",
            "Requirements:\nAge under 30",
            "failed",
            "rejected_output",
        ),
        (
            "malformed",
            "Requirements:\nRust systems experience",
            "failed",
            "malformed_output",
        ),
        (
            "failure",
            "Requirements:\nRust systems experience",
            "failed",
            "unavailable",
        ),
        (
            "incomplete",
            "Requirements:\nRust systems experience",
            "incomplete",
            "incomplete_output",
        ),
        (
            "cancel",
            "Requirements:\nRust systems experience",
            "cancelled",
            "cancelled",
        ),
    ] {
        std::env::set_var(
            "JOBFINDER_FAKE_JEV",
            if mode == "cancel" { "success" } else { mode },
        );
        let mut request = submit();
        request["posting"] = json!(posting);
        let result = if mode == "cancel" {
            fixture.cancel_after_output("start_evaluation", request)
        } else {
            fixture.call("start_evaluation", request).unwrap()
        };
        let terminal = assert_terminal_record(fixture, &result, lifecycle, outcome);
        assert_eq!(terminal["report"], result["acceptedReport"]);
        if lifecycle == "completed" {
            assert_eq!(result["lifecycle"], "accepted");
            assert_eq!(result["reportRunId"], result["runs"][0]["id"]);
            assert_eq!(result["acceptedReport"]["score"], 0);
            accepted = result;
        } else {
            assert_eq!(result["lifecycle"], lifecycle);
            assert!(result["acceptedReport"].is_null() && result["reportRunId"].is_null());
        }
    }
    for (mode, lifecycle, outcome) in [
        ("malformed", "failed", "malformed_output"),
        ("failure", "failed", "unavailable"),
        ("incomplete", "incomplete", "incomplete_output"),
        ("cancel", "cancelled", "cancelled"),
    ] {
        std::env::set_var(
            "JOBFINDER_FAKE_JEV",
            if mode == "cancel" { "success" } else { mode },
        );
        let result = if mode == "cancel" {
            fixture.cancel_after_output("retry_evaluation", retry(&accepted))
        } else {
            fixture.call("retry_evaluation", retry(&accepted)).unwrap()
        };
        let terminal = assert_terminal_record(fixture, &result, lifecycle, outcome);
        assert!(
            terminal["report"].is_null(),
            "an unsuccessful retry has no new accepted report"
        );
        assert_eq!(result["lifecycle"], "accepted");
        assert_eq!(result["acceptedReport"], accepted["acceptedReport"]);
        assert_eq!(result["reportRunId"], accepted["reportRunId"]);
        assert_eq!(result["runs"][0], accepted["runs"][0]);
        accepted = result;
    }
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
}

#[test]
fn session_terminal_outcomes_agree_with_events_and_reload() {
    terminal_outcomes(&Fixture::new());
}

#[test]
fn postgres_terminal_outcomes_agree_with_events_and_reload() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    terminal_outcomes(&fixture);
}

fn changed_retry_preserves_accepted_history(fixture: &Fixture) {
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    let mut request = submit();
    request["paths"] = json!([source]);
    let accepted = fixture.call("start_evaluation", request).unwrap();
    assert_eq!(accepted["acceptedReport"]["score"], 100);
    fixture.take_events();
    std::fs::remove_file(source).unwrap();
    // The existing adapter classifies r0 as a responsibility, producing a valid
    // but different report with no scoreable requirements, using frozen inputs.
    std::env::set_var("JOBFINDER_FAKE_JEV", "classification_mix");
    let retained = fixture.call("retry_evaluation", retry(&accepted)).unwrap();
    for field in ["posting", "snapshots", "acceptedReport", "reportRunId"] {
        assert_eq!(retained[field], accepted[field]);
    }
    assert_eq!(retained["runs"].as_array().unwrap().len(), 2);
    assert_eq!(retained["runs"][0], accepted["runs"][0]);
    assert_eq!(retained["runs"][1]["priorRunId"], accepted["reportRunId"]);
    assert_ne!(retained["runs"][1]["id"], retained["reportRunId"]);
    assert_ne!(
        retained["runs"][1]["diagnostics"],
        accepted["runs"][0]["diagnostics"]
    );
    let terminal = assert_terminal_record(fixture, &retained, "completed", "completed");
    assert_eq!(terminal["report"]["score"], 0);
    assert_eq!(
        terminal["report"]["criteria"][0]["title"],
        "Available evidence"
    );
    assert_ne!(terminal["report"], retained["acceptedReport"]);
}

#[test]
fn session_changed_result_retry_preserves_accepted_history() {
    changed_retry_preserves_accepted_history(&Fixture::new());
}

#[test]
fn postgres_changed_result_retry_preserves_accepted_history() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    changed_retry_preserves_accepted_history(&fixture);
}

fn recalculate(evaluation: &Value, confirmations: Value) -> Value {
    json!({"evaluation_id": evaluation["id"], "prior_run_id": evaluation["reportRunId"],
        "confirmations": confirmations})
}

fn retries_and_recalculation_preserve_selected_history(fixture: &Fixture, durable: bool) {
    let mut submission = submit();
    submission["posting"] =
        json!("# Requirements\nRust systems experience\n# Preferred\nRust systems experience");
    let original = fixture.call("start_evaluation", submission).unwrap();
    fixture.take_events();
    assert_eq!(original["acceptedReport"]["score"], 0);
    assert_eq!(
        original["acceptedReport"]["criteria"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let operation = pending(&fixture.window, "retry_evaluation", retry(&original));
    gate.wait();
    // Recalculation remains available during retry and selects a report before
    // the older engine result is recorded. Neither adapter may replace it.
    let choices = json!([{"criterionIndex": 0, "verdict": "partially_have"}]);
    let recalculated = fixture
        .call(
            "recalculate_evaluation",
            recalculate(&original, choices.clone()),
        )
        .unwrap();
    gate.open();
    let retained = operation.join().unwrap().unwrap();
    assert_eq!(recalculated["acceptedReport"]["score"], 50);
    for criterion in recalculated["acceptedReport"]["criteria"]
        .as_array()
        .unwrap()
    {
        assert_eq!(
            criterion["status"], "partially_meets",
            "duplicate titles share one Confirmation"
        );
        assert_eq!(criterion["weight"], 50);
        assert_eq!(criterion["qualification"]["source"], "confirmed_by_you");
    }
    assert_ne!(recalculated["reportRunId"], original["reportRunId"]);
    let local = &recalculated["runs"][1];
    assert_eq!(local["id"], recalculated["reportRunId"]);
    assert_eq!(local["priorRunId"], original["reportRunId"]);
    assert_eq!(local["prompt"], format!("Recalculate Run {} from user confirmations; retain weights and use the existing score aggregation.", original["reportRunId"].as_str().unwrap()));
    for (field, expected) in [
        ("model", "jobfinder.local"),
        ("provider", "local"),
        ("endpoint", "local"),
        ("effort", "user-confirmation"),
        ("lifecycle", "completed"),
    ] {
        assert_eq!(local[field], expected);
    }
    for field in ["promptVersion", "contractVersion"] {
        assert_eq!(local[field], original["runs"][0][field]);
    }
    let bytes: Vec<u8> =
        serde_json::from_value(local["diagnostics"][0]["content"].clone()).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), choices);
    assert_eq!(retained["acceptedReport"], recalculated["acceptedReport"]);
    assert_eq!(retained["reportRunId"], local["id"]);
    assert_eq!(retained["runs"][2]["priorRunId"], original["reportRunId"]);
    assert_eq!(
        &retained["runs"].as_array().unwrap()[..2],
        recalculated["runs"].as_array().unwrap()
    );
    assert_eq!(
        assert_terminal_record(fixture, &retained, "completed", "completed")["report"]["score"],
        0
    );

    let mut previous = retained;
    for (mode, lifecycle, outcome) in [
        ("classification_mix", "completed", "completed"),
        ("failure", "failed", "unavailable"),
    ] {
        std::env::set_var("JOBFINDER_FAKE_JEV", mode);
        let mut request = retry(&previous);
        request["prior_run_id"] =
            previous["runs"].as_array().unwrap().last().unwrap()["id"].clone();
        let result = fixture.call("retry_evaluation", request.clone()).unwrap();
        let terminal = assert_terminal_record(fixture, &result, lifecycle, outcome);
        assert_eq!(
            terminal["report"]["score"],
            if lifecycle == "completed" {
                json!(if durable { 50 } else { 0 })
            } else {
                Value::Null
            }
        );
        for field in [
            "lifecycle",
            "posting",
            "snapshots",
            "acceptedReport",
            "reportRunId",
        ] {
            assert_eq!(result[field], previous[field], "retry changed {field}");
        }
        let old_runs = previous["runs"].as_array().unwrap();
        assert_eq!(
            &result["runs"].as_array().unwrap()[..old_runs.len()],
            old_runs
        );
        assert_eq!(
            result["runs"].as_array().unwrap().last().unwrap()["priorRunId"],
            request["prior_run_id"]
        );
        previous = result;
    }

    let remembered = fixture
        .call("list_remembered_qualifications", json!({}))
        .unwrap();
    if durable {
        assert_eq!(remembered.as_array().unwrap().len(), 1);
        assert_eq!(
            remembered[0]["normalizedStatement"],
            "rust systems experience"
        );
        assert_eq!(remembered[0]["verdict"], "partially_have");
    } else {
        assert_eq!(remembered, json!([]));
    }
    for prior in [
        original["reportRunId"].clone(),
        previous["runs"].as_array().unwrap().last().unwrap()["id"].clone(),
    ] {
        let mut request = recalculate(&previous, choices.clone());
        request["prior_run_id"] = prior;
        assert_eq!(
            fixture.call("recalculate_evaluation", request).unwrap_err()["code"],
            "conflict"
        );
    }
    for invalid in [
        json!([]),
        json!([{"criterionIndex": 64, "verdict": "have"}]),
        json!([{"criterionIndex": 0, "verdict": "have"}, {"criterionIndex": 0, "verdict": "have_not"}]),
        json!([{"criterionIndex": 0, "verdict": "have"}, {"criterionIndex": 1, "verdict": "have_not"}]),
    ] {
        assert_eq!(
            fixture
                .call("recalculate_evaluation", recalculate(&previous, invalid))
                .unwrap_err()["code"],
            "invalid"
        );
    }
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": original["id"]}))
            .unwrap(),
        previous
    );
    assert_eq!(
        fixture
            .call("list_remembered_qualifications", json!({}))
            .unwrap(),
        remembered
    );

    std::env::set_var("JOBFINDER_FAKE_JEV", "success");
    let other = fixture.call("start_evaluation", submit()).unwrap();
    fixture.take_events();
    let mut cross_retry = retry(&previous);
    cross_retry["prior_run_id"] = other["reportRunId"].clone();
    assert_eq!(
        fixture.call("retry_evaluation", cross_retry).unwrap_err()["code"],
        "conflict"
    );
    let mut cross_recalculation = recalculate(&previous, choices);
    cross_recalculation["prior_run_id"] = other["reportRunId"].clone();
    assert_eq!(
        fixture
            .call("recalculate_evaluation", cross_recalculation)
            .unwrap_err()["code"],
        "conflict"
    );
    assert_eq!(fixture.call("persist_run", json!({"request": {
        "evaluationId": previous["id"], "priorRunId": other["reportRunId"], "prompt": "Rejected cross-Evaluation link",
        "promptVersion": evaluation::PROMPT_VERSION, "contractVersion": evaluation::CONTRACT_VERSION,
        "model": "unresolved", "effort": "structured-decision", "lifecycle": "failed",
    }})).unwrap_err()["code"], "conflict");
    assert!(fixture.take_events().is_empty());
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": original["id"]}))
            .unwrap(),
        previous
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": other["id"]}))
            .unwrap(),
        other
    );
}

#[test]
fn session_retries_and_recalculation_preserve_selected_history() {
    retries_and_recalculation_preserve_selected_history(&Fixture::new(), false);
}

#[test]
fn postgres_retries_and_recalculation_preserve_selected_history() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    retries_and_recalculation_preserve_selected_history(&fixture, true);
}

fn retry_uses_frozen_inputs_and_current_policy(fixture: &mut Fixture, durable: bool) {
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "FROZEN_CAREER Rust systems experience").unwrap();
    let mut submission = submit();
    submission["paths"] = json!([source]);
    std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
    let failed = fixture.call("start_evaluation", submission).unwrap();
    assert_eq!(failed["lifecycle"], "failed");
    assert!(failed["acceptedReport"].is_null() && failed["reportRunId"].is_null());
    fixture.take_events();
    let replacement = source.with_file_name("replacement.md");
    std::fs::write(&replacement, "UNRELATED_NEW_SELECTION").unwrap();
    std::fs::write(&source, "CHANGED_CAREER without experience").unwrap();
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    fixture.config.decision_provider = "local".into();
    fixture.config.career_material_paths = vec![replacement.to_string_lossy().into_owned()];
    let mut previous = failed.clone();
    for (index, verdict) in ["have_not", "have"].into_iter().enumerate() {
        let memory = fixture.call(
            "remember_qualification",
            json!({"statement": "Rust systems experience", "verdict": verdict}),
        );
        if durable {
            assert_eq!(memory.unwrap()["verdict"], verdict);
        } else {
            assert_eq!(memory.unwrap_err()["code"], "missing");
        }
        let (endpoint, server) = tauri::async_runtime::block_on(
            jev::tests::provider_contract_fixture("retry-policy-model"),
        );
        fixture.config.decision_endpoint = endpoint.clone();
        fixture.save_config();
        if index == 1 {
            std::fs::remove_file(&source).unwrap();
        }
        let request = json!({"evaluation_id": failed["id"], "prior_run_id": previous["runs"].as_array().unwrap().last().unwrap()["id"],
            "timeout_ms": 5000, "on_event": "__CHANNEL__:2"});
        let retained = fixture.call("retry_evaluation", request.clone()).unwrap();
        let terminal = assert_terminal_record(fixture, &retained, "completed", "completed");
        assert_eq!(
            terminal["report"]["score"],
            if durable && index == 0 { 0 } else { 100 }
        );
        if durable {
            assert_eq!(
                terminal["report"]["criteria"][0]["qualification"]["source"],
                "remembered"
            );
            assert_eq!(
                terminal["report"]["criteria"][0]["qualification"]["verdict"],
                verdict
            );
        } else {
            assert!(terminal["report"]["criteria"][0]["qualification"].is_null());
            assert_eq!(
                fixture
                    .call("list_remembered_qualifications", json!({}))
                    .unwrap(),
                json!([])
            );
            assert_eq!(
                fixture.call("list_evaluations", json!({})).unwrap(),
                json!([])
            );
        }
        for field in ["posting", "snapshots"] {
            assert_eq!(retained[field], failed[field]);
        }
        assert_eq!(retained["runs"][0], failed["runs"][0]);
        let latest = retained["runs"].as_array().unwrap().last().unwrap();
        assert_eq!(latest["priorRunId"], request["prior_run_id"]);
        assert_eq!(latest["provider"], "local");
        assert_eq!(latest["endpoint"], endpoint);
        assert_eq!(latest["model"], "retry-policy-model");
        if index == 0 {
            assert_eq!(
                retained["reportRunId"], latest["id"],
                "retry may supply first acceptance"
            );
        } else {
            assert_eq!(retained["acceptedReport"], previous["acceptedReport"]);
            assert_eq!(retained["reportRunId"], previous["reportRunId"]);
            assert_ne!(retained["reportRunId"], latest["id"]);
        }
        let requests = tauri::async_runtime::block_on(server).unwrap();
        assert_eq!(
            requests.len(),
            2,
            "classification and career matching use the selected recipient"
        );
        assert!(requests[0].contains("Rust systems experience"));
        assert!(requests[1].contains("FROZEN_CAREER"));
        assert!(requests
            .iter()
            .all(|request| !request.contains("CHANGED_CAREER")
                && !request.contains("UNRELATED_NEW_SELECTION")));
        previous = retained;
    }
    // The selected local server is now gone. No fallback may rescue this Run.
    let mut request = retry(&previous);
    request["timeout_ms"] = json!(10000);
    let unavailable = fixture.call("retry_evaluation", request).unwrap();
    assert_terminal_record(fixture, &unavailable, "failed", "unavailable");
    assert_eq!(unavailable["acceptedReport"], previous["acceptedReport"]);
    assert_eq!(unavailable["reportRunId"], previous["reportRunId"]);
    let latest = unavailable["runs"].as_array().unwrap().last().unwrap();
    assert_eq!(latest["provider"], "local");
    assert_eq!(latest["endpoint"], fixture.config.decision_endpoint);
}

#[test]
fn session_retry_uses_frozen_inputs_and_never_remembers_qualifications() {
    retry_uses_frozen_inputs_and_current_policy(&mut Fixture::new(), false);
}

#[test]
fn postgres_retry_uses_frozen_inputs_and_current_qualifications_and_provider() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    retry_uses_frozen_inputs_and_current_policy(&mut fixture, true);
}

#[test]
fn postgres_recalculation_rolls_back_memory_and_rejects_queued_stale_work() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let mut submission = submit();
    submission["posting"] = json!("Requirements:\nRust systems experience\nGerman B2");
    let original = fixture.call("start_evaluation", submission).unwrap();
    fixture.take_events();
    fixture
        .call(
            "remember_qualification",
            json!({"statement": "Rust systems experience", "verdict": "have_not"}),
        )
        .unwrap();
    let remembered = fixture
        .call("list_remembered_qualifications", json!({}))
        .unwrap();
    let choices =
        json!([{"criterionIndex": 0, "verdict": "have"}, {"criterionIndex": 1, "verdict": "have"}]);
    let request = recalculate(&original, choices);
    // Fail at COMMIT after both memory writes, the Run, report and stage timings.
    database.sql("CREATE FUNCTION reject_test_recalculation() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE commit detail'; END $$; CREATE CONSTRAINT TRIGGER reject_test_recalculation AFTER INSERT ON recalculated_reports DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION reject_test_recalculation()");
    let error = fixture
        .call("recalculate_evaluation", request.clone())
        .unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert_eq!(error["message"], "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.");
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": original["id"]}))
            .unwrap(),
        original
    );
    assert_eq!(
        fixture
            .call("list_remembered_qualifications", json!({}))
            .unwrap(),
        remembered
    );
    database.sql("DROP TRIGGER reject_test_recalculation ON recalculated_reports; DROP FUNCTION reject_test_recalculation()");

    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(
        sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
            .bind(original["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&mut *transaction),
    )
    .unwrap();
    let first = pending(&fixture.window, "recalculate_evaluation", request.clone());
    let second = pending(&fixture.window, "recalculate_evaluation", request);
    database.wait_for_blocked_write();
    let before_commit = fixture
        .call("load_evaluation", json!({"evaluation_id": original["id"]}))
        .unwrap();
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let results = [first.join().unwrap(), second.join().unwrap()];
    assert_eq!(before_commit, original);
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let winner = results
        .iter()
        .find_map(|result| result.as_ref().ok())
        .unwrap();
    let stale = results
        .iter()
        .find_map(|result| result.as_ref().err())
        .unwrap();
    assert_eq!(stale["code"], "conflict");
    assert_eq!(winner["acceptedReport"]["score"], 100);
    assert_eq!(winner["runs"].as_array().unwrap().len(), 2);
    assert_eq!(winner["runs"][0], original["runs"][0]);
    assert_eq!(winner["reportRunId"], winner["runs"][1]["id"]);
    let memories = fixture
        .call("list_remembered_qualifications", json!({}))
        .unwrap();
    assert_eq!(memories.as_array().unwrap().len(), 2);
    assert!(memories
        .as_array()
        .unwrap()
        .iter()
        .all(|memory| memory["verdict"] == "have"));
    let sealed = tauri::async_runtime::block_on(storage::load_run_report(
        &database.pool,
        original["id"].as_str().unwrap(),
        original["reportRunId"].as_str().unwrap(),
    ))
    .unwrap()
    .unwrap();
    assert_eq!(sealed, original["acceptedReport"]);
    // Keep immutable database protections active, including original provenance.
    for query in [
        "UPDATE evaluations SET accepted_report = '{}'",
        "UPDATE evaluations SET accepted_run_id = NULL",
        "UPDATE recalculated_reports SET report = '{}'",
        "UPDATE runs SET model = 'rewritten'",
        "UPDATE diagnostics SET content = content",
        "UPDATE run_stage_timings SET model_run_ms = 1",
    ] {
        assert!(
            tauri::async_runtime::block_on(sqlx::raw_sql(query).execute(&database.pool)).is_err(),
            "{query}"
        );
    }
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": original["id"]}))
            .unwrap(),
        *winner
    );
    assert!(
        fixture.take_events().is_empty(),
        "local recalculation has no engine lifecycle channel"
    );
}

fn direct() -> Value {
    json!({"request": {"posting": "Seeking a Rust developer", "paths": [], "kinds": ["cv"], "generator": "opencode"}})
}

fn assert_rejected_generation(
    fixture: &Fixture,
    before: &Value,
    lifecycle: &str,
    outcome: &str,
) -> Value {
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": before["id"]}))
        .unwrap();
    for field in [
        "posting",
        "snapshots",
        "lifecycle",
        "acceptedReport",
        "reportRunId",
        "documents",
    ] {
        assert_eq!(
            loaded[field], before[field],
            "generation rejection changed {field}"
        );
    }
    let count = before["runs"].as_array().unwrap().len();
    let runs = loaded["runs"].as_array().unwrap();
    assert_eq!(runs.len(), count + 1);
    assert_eq!(&runs[..count], before["runs"].as_array().unwrap());
    let run = &runs[count];
    assert_eq!(run["purpose"], "document_generation");
    assert_eq!(run["priorRunId"], before["reportRunId"]);
    assert_eq!(run["lifecycle"], lifecycle);
    assert_eq!(run["provider"], "opencode");
    assert_eq!(run["endpoint"], "unknown");
    assert!(run["startedAt"].is_string() && run["finishedAt"].is_string());
    assert!(run["durationMs"].as_i64().unwrap() >= 0);
    for field in [
        "promptBuildMs",
        "modelRunMs",
        "normalizationMs",
        "persistenceMs",
    ] {
        assert!(run["stageTimings"][field].as_i64().unwrap() >= 0);
    }
    assert_eq!(
        run["diagnostics"].as_array().unwrap().len(),
        1,
        "raw rejected output must not be retained"
    );
    assert_eq!(run["diagnostics"][0]["kind"], "generation_outcome");
    let bytes =
        serde_json::from_value::<Vec<u8>>(run["diagnostics"][0]["content"].clone()).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATE"));
    let diagnostic: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(diagnostic["outcome"], outcome);
    loaded
}

#[test]
fn postgres_changed_content_replacement_requires_a_new_generation_identity() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    let edited = fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# My saved edit"}),
        )
        .unwrap();
    assert_eq!(edited["generatedContent"], documents[0]["generatedContent"]);
    let saved = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let generation = &saved["runs"][1];
    assert_eq!(generation["purpose"], "document_generation");
    assert_eq!(generation["priorRunId"], accepted["reportRunId"]);
    assert_eq!(documents[0]["generationRunId"], generation["id"]);
    assert_eq!(edited["generationRunId"], generation["id"]);
    assert_eq!(generation["model"], "fake-model");
    assert_eq!(generation["provider"], "opencode");
    assert_eq!(
        generation["endpoint"], "unknown",
        "OpenCode's downstream recipient was not observed"
    );
    assert_eq!(generation["effort"], "low");
    assert_eq!(generation["promptVersion"], "documents.v3");
    assert_eq!(generation["contractVersion"], "jobfinder.run.v1");
    assert!(generation["prompt"]
        .as_str()
        .unwrap()
        .contains("Accepted report:"));
    assert_eq!(generation["lifecycle"], "completed");
    assert!(generation["durationMs"].as_i64().unwrap() >= 0);
    for field in [
        "promptBuildMs",
        "modelRunMs",
        "normalizationMs",
        "persistenceMs",
    ] {
        assert!(generation["stageTimings"][field].as_i64().unwrap() >= 0);
    }
    assert_eq!(generation["diagnostics"][0]["kind"], "stdout");
    assert_eq!(generation["diagnostics"][0]["content"], json!(b"fake"));
    // The explanation comes last and claims nothing about the CV lines used.
    let explanation = generation["diagnostics"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(explanation["kind"], "document_explanation");
    let bytes = serde_json::from_value::<Vec<u8>>(explanation["content"].clone()).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"version": 1, "generator": "opencode", "company": null,
            "coverLetter": null, "cv": null, "truncated": false})
    );
    assert_eq!(
        fixture
            .call("generate_documents", generate(&accepted, false))
            .unwrap_err()["code"],
        "document_exists"
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        saved
    );
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
    let replaced = fixture
        .call("generate_documents", generate(&accepted, true))
        .unwrap();
    let reloaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    assert_eq!(replaced[0]["id"], edited["id"]);
    assert_ne!(replaced[0]["generatedContent"], edited["generatedContent"]);
    assert_eq!(replaced[0]["content"], replaced[0]["generatedContent"]);
    assert_ne!(replaced[0]["generationRunId"], generation["id"]);
    assert_eq!(replaced[0]["generationRunId"], reloaded["runs"][2]["id"]);
    assert_eq!(reloaded["runs"][2]["priorRunId"], accepted["reportRunId"]);
    assert_eq!(reloaded["runs"][2]["model"], "provider/model");
    assert_eq!(reloaded["runs"][1], *generation);
    assert_eq!(reloaded["documents"], replaced);
    assert_eq!(reloaded["reportRunId"], accepted["reportRunId"]);
    assert_eq!(reloaded["acceptedReport"], accepted["acceptedReport"]);
}

#[test]
fn postgres_generation_activity_cannot_be_an_evaluation_retry_target() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    let saved = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let generation_id = &documents[0]["generationRunId"];
    fixture.take_events();
    let rejected = fixture
        .call(
            "retry_evaluation",
            json!({"evaluation_id": accepted["id"],
        "prior_run_id": generation_id, "timeout_ms": null, "on_event": "__CHANNEL__:2"}),
        )
        .unwrap_err();
    assert_eq!(
        rejected,
        json!({"code": "conflict", "message": "Document-generation Runs cannot be retried as Evaluations. Choose an Evaluation Run or generate documents again."})
    );
    assert_eq!(fixture.call("persist_run", json!({"request": {
        "evaluationId": accepted["id"], "priorRunId": generation_id, "prompt": "Not an Evaluation retry",
        "promptVersion": evaluation::PROMPT_VERSION, "contractVersion": evaluation::CONTRACT_VERSION,
        "model": "fake-jev", "effort": "structured-decision", "lifecycle": "completed",
    }})).unwrap_err()["code"], "conflict");
    assert!(
        fixture.take_events().is_empty(),
        "rejected generation targets must not execute the Decision Engine"
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        saved
    );
    let retried = fixture.call("retry_evaluation", retry(&accepted)).unwrap();
    assert_eq!(retried["runs"][2]["purpose"], "evaluation");
    assert_eq!(retried["runs"][2]["priorRunId"], accepted["reportRunId"]);
    assert_eq!(retried["reportRunId"], accepted["reportRunId"]);
    assert_eq!(retried["acceptedReport"], accepted["acceptedReport"]);
    assert_eq!(
        &retried["runs"].as_array().unwrap()[..2],
        saved["runs"].as_array().unwrap()
    );
    assert_eq!(retried["documents"], documents);
    let recalculated = fixture
        .call(
            "recalculate_evaluation",
            recalculate(&retried, json!([{"criterionIndex": 0, "verdict": "have"}])),
        )
        .unwrap();
    let replacement = fixture
        .call("generate_documents", generate(&recalculated, true))
        .unwrap();
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    assert_eq!(loaded["runs"][4]["purpose"], "document_generation");
    assert_eq!(
        loaded["runs"][4]["priorRunId"], recalculated["reportRunId"],
        "generation after recalculation uses that report producer"
    );
    assert_eq!(replacement[0]["generationRunId"], loaded["runs"][4]["id"]);
    assert_eq!(loaded["reportRunId"], recalculated["reportRunId"]);
    assert_eq!(loaded["acceptedReport"], recalculated["acceptedReport"]);
}

#[test]
fn postgres_multikind_generation_rolls_back_all_documents_and_successful_runs() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let mut request = generate(&accepted, false);
    request["request"]["kinds"] = json!(["cv", "cover_letter"]);
    fixture.take_events();
    for replace in [false, true] {
        let before = fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap();
        request["request"]["replaceExisting"] = json!(replace);
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
        for (install, remove, retained) in [
            // cv has already been inserted/replaced when the second kind fails.
            ("CREATE FUNCTION reject_test_kind() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind = 'cover_letter' THEN RAISE EXCEPTION 'PRIVATE second-kind failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER reject_test_kind BEFORE INSERT ON generated_documents FOR EACH ROW EXECUTE FUNCTION reject_test_kind()",
             "DROP TRIGGER reject_test_kind ON generated_documents; DROP FUNCTION reject_test_kind()", true),
            ("CREATE FUNCTION reject_test_stdout() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE diagnostic failure'; END $$; CREATE TRIGGER reject_test_stdout BEFORE INSERT ON diagnostics FOR EACH ROW WHEN (NEW.kind = 'stdout') EXECUTE FUNCTION reject_test_stdout()",
             "DROP TRIGGER reject_test_stdout ON diagnostics; DROP FUNCTION reject_test_stdout()", true),
            // Both documents, Run and diagnostics have been written before timings.
            ("CREATE FUNCTION reject_test_timings() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE timing failure'; END $$; CREATE TRIGGER reject_test_timings BEFORE INSERT ON run_stage_timings FOR EACH ROW EXECUTE FUNCTION reject_test_timings()",
             "DROP TRIGGER reject_test_timings ON run_stage_timings; DROP FUNCTION reject_test_timings()", false),
            // Check COMMIT failure after every insert, including stage timings.
            ("CREATE FUNCTION reject_test_generation_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE commit failure'; END $$; CREATE CONSTRAINT TRIGGER reject_test_generation_commit AFTER INSERT ON runs DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.purpose = 'document_generation') EXECUTE FUNCTION reject_test_generation_commit()",
             "DROP TRIGGER reject_test_generation_commit ON runs; DROP FUNCTION reject_test_generation_commit()", false),
            ("CREATE FUNCTION reject_test_success_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE successful COMMIT failure'; END $$; CREATE CONSTRAINT TRIGGER reject_test_success_commit AFTER INSERT ON runs DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.purpose = 'document_generation' AND NEW.lifecycle = 'completed') EXECUTE FUNCTION reject_test_success_commit()",
             "DROP TRIGGER reject_test_success_commit ON runs; DROP FUNCTION reject_test_success_commit()", true),
            // query_canceled is a confirmed COMMIT rollback, not a lost response.
            ("CREATE FUNCTION cancel_test_success_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION USING ERRCODE = '57014', MESSAGE = 'PRIVATE cancellation during COMMIT'; END $$; CREATE CONSTRAINT TRIGGER cancel_test_success_commit AFTER INSERT ON runs DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.purpose = 'document_generation' AND NEW.lifecycle = 'completed') EXECUTE FUNCTION cancel_test_success_commit()",
             "DROP TRIGGER cancel_test_success_commit ON runs; DROP FUNCTION cancel_test_success_commit()", true),
        ] {
            let prior = fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap();
            database.sql(install);
            let error = fixture.call("generate_documents", request.clone()).unwrap_err();
            assert_eq!(error, json!({"code": "unavailable", "message": "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry."}));
            if retained {
                assert_rejected_generation(&fixture, &prior, "failed", "persistence_failed");
            } else {
                assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), prior,
                    "a failure affecting terminal storage cannot claim retained history");
            }
            assert!(std::fs::read_dir(&fixture.config.working_directory).unwrap().next().is_none());
            assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"], "cv");
            database.sql(remove);
        }
        let prior = fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap();
        let documents = fixture.call("generate_documents", request.clone()).unwrap();
        let saved = fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap();
        let generation = saved["runs"].as_array().unwrap().last().unwrap();
        assert_eq!(
            saved["runs"].as_array().unwrap().len(),
            prior["runs"].as_array().unwrap().len() + 1
        );
        assert_eq!(generation["purpose"], "document_generation");
        assert_eq!(generation["priorRunId"], accepted["reportRunId"]);
        assert!(generation["stageTimings"].is_object());
        for document in documents.as_array().unwrap() {
            assert_eq!(document["generationRunId"], generation["id"]);
            assert_eq!(document["content"], document["generatedContent"]);
            if replace {
                let old = before["documents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|old| old["kind"] == document["kind"])
                    .unwrap();
                assert_eq!(document["id"], old["id"]);
                assert_ne!(document["generatedContent"], old["generatedContent"]);
                assert_ne!(document["generationRunId"], old["generationRunId"]);
            }
            let edited = fixture.call("save_generated_document", json!({"evaluationId": accepted["id"],
                "documentId": document["id"], "content": format!("Saved {} edit", document["kind"])})).unwrap();
            assert_eq!(edited["generatedContent"], document["generatedContent"]);
            assert_eq!(edited["generationRunId"], document["generationRunId"]);
        }
    }
    let saved = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let restarted = app(fixture._root.path());
    let window = tauri::WebviewWindowBuilder::new(&restarted, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        session_tests::call(
            &window,
            "load_evaluation",
            json!({"evaluation_id": accepted["id"]})
        )
        .unwrap(),
        saved
    );
    assert!(
        fixture.take_events().is_empty(),
        "generation does not publish Evaluation lifecycle events"
    );
}

fn assert_frozen_document(
    fixture: &Fixture,
    document: &Value,
    bytes: &[u8],
    kinds: &[&str],
    score: Option<u8>,
    source: &std::path::Path,
) {
    let echoed: Value = serde_json::from_str(document["content"].as_str().unwrap()).unwrap();
    assert_eq!(echoed["snapshots"], json!([bytes]));
    let prompt = echoed["prompt"].as_str().unwrap();
    assert!(prompt.contains("Rust systems experience"));
    assert!(prompt.contains("Do not write, edit, rename, or create any files"));
    assert!(prompt.contains("snapshot-0.bin"));
    assert!(!prompt.contains(source.to_string_lossy().as_ref()));
    assert_eq!(prompt.contains("\nAccepted report:\n"), score.is_some());
    if let Some(score) = score {
        let summary: Value = serde_json::from_str(
            prompt
                .split_once("\nAccepted report:\n")
                .unwrap()
                .1
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(summary["score"], score);
    }
    let requested = prompt.split_once("Requested document kinds:\n").unwrap().1;
    assert_eq!(
        requested.lines().collect::<Vec<_>>(),
        kinds
            .iter()
            .map(|kind| format!("- {kind}"))
            .collect::<Vec<_>>()
    );
    let directory = prompt
        .split_once("\nFrozen directory:\n")
        .unwrap()
        .1
        .lines()
        .next()
        .unwrap();
    assert_eq!(
        std::path::Path::new(directory).parent().unwrap(),
        std::path::Path::new(&fixture.config.working_directory)
    );
    assert!(
        !std::path::Path::new(directory).exists(),
        "cleanup must finish before success"
    );
}

#[test]
fn direct_documents_capture_fresh_sources_without_history_or_evaluation_readiness() {
    let fixture = Fixture::new();
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
    for kinds in [vec!["cv"], vec!["cover_letter"], vec!["cover_letter", "cv"]] {
        let bytes = format!("Rust systems experience, fresh {}", kinds.join("+"));
        std::fs::write(&source, &bytes).unwrap();
        let before = session_tests::disk(fixture._root.path());
        let request = json!({"request": {"posting": "Rust systems experience", "paths": [source], "kinds": kinds, "generator": "opencode"}});
        let generated = fixture.call("generate_documents_direct", request).unwrap();
        // jobFinder cannot observe which CV lines OpenCode used, and this
        // request carries no company details.
        assert_eq!(
            generated["explanation"],
            json!({"version": 1, "generator": "opencode", "company": null,
                "coverLetter": null, "cv": null, "truncated": false})
        );
        let documents = &generated["documents"];
        assert_eq!(documents.as_array().unwrap().len(), kinds.len());
        for document in documents.as_array().unwrap() {
            assert_frozen_document(&fixture, document, bytes.as_bytes(), &kinds, None, &source);
        }
        assert_eq!(
            session_tests::disk(fixture._root.path()),
            before,
            "drafts must not change sources or persist history"
        );
        assert_eq!(
            fixture.call("list_evaluations", json!({})).unwrap(),
            json!([])
        );
        assert!(
            fixture.take_events().is_empty(),
            "generation does not stream Evaluation events"
        );
    }
    let outside = fixture._root.path().join("PRIVATE-outside.md");
    std::fs::write(&outside, "PRIVATE unauthorized bytes").unwrap();
    let before = session_tests::disk(fixture._root.path());
    let rejected = fixture
        .call(
            "generate_documents_direct",
            json!({"request": {
                "posting": "Rust systems experience", "paths": [outside], "kinds": ["cv"], "generator": "opencode",
            }}),
        )
        .unwrap_err();
    assert_eq!(
        rejected,
        json!({"code": "denied", "message": "The requested sources could not be captured within the saved boundary. Review the selected paths and retry; no documents were generated."})
    );
    assert_eq!(session_tests::disk(fixture._root.path()), before);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
}

#[test]
fn opencode_receives_confirmed_company_details_only_for_a_cover_letter() {
    let fixture = Fixture::new();
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
    let company = json!({"name": " Contoso ", "role": "Data Engineer",
        "focus": "builds analytics for retailers.", "source": "website",
        "sourceUrl": "https://contoso.example/about"});
    let request = |kinds: Value| {
        with_company(
            json!({"request": {"posting": "Rust systems experience", "paths": [source], "kinds": kinds, "generator": "opencode"}}),
            company.clone(),
        )
    };
    let prompt = |generated: &Value| -> String {
        let echoed: Value =
            serde_json::from_str(generated["documents"][0]["content"].as_str().unwrap()).unwrap();
        echoed["prompt"].as_str().unwrap().to_string()
    };

    let generated = fixture
        .call(
            "generate_documents_direct",
            request(json!(["cover_letter"])),
        )
        .unwrap();
    let letter_prompt = prompt(&generated);
    assert!(letter_prompt.contains(
        "<company_details>\n- Company: Contoso\n- Role: Data Engineer\n- What the company does: Contoso builds analytics for retailers\n</company_details>\nFrozen directory:\n"
    ));
    assert!(letter_prompt.ends_with("Requested document kinds:\n- cover_letter\n"));
    // The explanation lists the normalised details the prompt carried.
    assert_eq!(
        generated["explanation"],
        json!({"version": 1, "generator": "opencode",
            "company": {"name": "Contoso", "role": "Data Engineer",
                "focus": "builds analytics for retailers", "source": "website",
                "sourceUrl": "https://contoso.example/about"},
            "coverLetter": null, "cv": null, "truncated": false})
    );

    // A CV-only request neither sends nor lists them.
    let generated = fixture
        .call("generate_documents_direct", request(json!(["cv"])))
        .unwrap();
    let cv_prompt = prompt(&generated);
    assert!(!cv_prompt.contains("company_details"));
    assert!(!cv_prompt.contains("Contoso"));
    assert_eq!(generated["explanation"]["company"], Value::Null);
}

#[test]
fn postgres_documents_use_frozen_evaluation_bytes_and_captured_report() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience, frozen").unwrap();
    let mut submission = submit();
    submission["paths"] = json!([source]);
    std::env::set_var("JOBFINDER_FAKE_JEV", "low_confidence");
    let accepted = fixture.call("start_evaluation", submission).unwrap();
    fixture.take_events();
    std::fs::remove_file(&source).unwrap();
    std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
    let kinds = ["cover_letter", "cv"];
    let request = json!({"request": {"evaluationId": accepted["id"], "kinds": kinds, "replaceExisting": false, "generator": "opencode"}});
    let documents = fixture.call("generate_documents", request.clone()).unwrap();
    for document in documents.as_array().unwrap() {
        assert_frozen_document(
            &fixture,
            document,
            b"Rust systems experience, frozen",
            &kinds,
            Some(0),
            &source,
        );
        fixture
            .call(
                "save_generated_document",
                json!({"evaluationId": accepted["id"],
            "documentId": document["id"], "content": format!("Saved {} edits", document["kind"])}),
            )
            .unwrap();
    }
    let before = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(
        &fixture.window,
        "generate_documents",
        json!({"request": {
            "evaluationId": accepted["id"], "kinds": kinds, "replaceExisting": true, "generator": "opencode",
        }}),
    );
    gate.wait();
    let recalculated = fixture
        .call(
            "recalculate_evaluation",
            recalculate(&accepted, json!([{"criterionIndex": 0, "verdict": "have"}])),
        )
        .unwrap();
    gate.open();
    let conflict = generation.join().unwrap().unwrap_err();
    assert_eq!(
        conflict,
        json!({"code": "conflict", "message": "The accepted report changed during document generation. Reload this Evaluation and generate again; existing documents and edits are preserved."})
    );
    assert_eq!(recalculated["acceptedReport"]["score"], 100);
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    assert_eq!(
        loaded["documents"], before["documents"],
        "a stale result must not replace either kind or saved edits"
    );
    for field in ["posting", "snapshots", "acceptedReport", "reportRunId"] {
        assert_eq!(loaded[field], recalculated[field]);
    }
    assert_eq!(
        &loaded["runs"].as_array().unwrap()[..3],
        recalculated["runs"].as_array().unwrap()
    );
    assert_eq!(loaded["runs"].as_array().unwrap().len(), 4);
    let stale = &loaded["runs"][3];
    assert_eq!(stale["purpose"], "document_generation");
    assert_eq!(stale["lifecycle"], "failed");
    assert_eq!(
        stale["priorRunId"], accepted["reportRunId"],
        "failed generation links to its captured report, not the newer selection"
    );
    let prompt_report: Value = serde_json::from_str(
        stale["prompt"]
            .as_str()
            .unwrap()
            .split_once("\nAccepted report:\n")
            .unwrap()
            .1
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(prompt_report["score"], 0);
    let diagnostic: Value = serde_json::from_slice(
        &serde_json::from_value::<Vec<u8>>(stale["diagnostics"][0]["content"].clone()).unwrap(),
    )
    .unwrap();
    assert_eq!(diagnostic["outcome"], "stale_report");
    assert!(std::fs::read_dir(&fixture.config.working_directory)
        .unwrap()
        .next()
        .is_none());
    assert!(!source.exists());
    assert_ne!(loaded["reportRunId"], accepted["reportRunId"]);
    assert!(fixture.take_events().is_empty());

    // Even with PostgreSQL connected and Generated Documents already saved,
    // direct tailoring captures fresh bytes without changing either history.
    std::fs::write(&source, "Rust systems experience, fresh direct draft").unwrap();
    let before = session_tests::disk(fixture._root.path());
    let history = fixture.call("list_evaluations", json!({})).unwrap();
    let drafts = fixture
        .call(
            "generate_documents_direct",
            json!({"request": {
                "posting": "Rust systems experience", "paths": [source], "kinds": kinds, "generator": "opencode",
            }}),
        )
        .unwrap();
    for document in drafts["documents"].as_array().unwrap() {
        assert_frozen_document(
            &fixture,
            document,
            b"Rust systems experience, fresh direct draft",
            &kinds,
            None,
            &source,
        );
    }
    assert_eq!(session_tests::disk(fixture._root.path()), before);
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        loaded
    );
    assert_eq!(
        fixture.call("list_evaluations", json!({})).unwrap(),
        history
    );
}

fn document_execution_outcomes(fixture: &Fixture, evaluation: Option<&Value>) {
    let command = if evaluation.is_some() {
        "generate_documents"
    } else {
        "generate_documents_direct"
    };
    let mut before = evaluation.map(|evaluation| {
        fixture
            .call(
                "load_evaluation",
                json!({"evaluation_id": evaluation["id"]}),
            )
            .unwrap()
    });
    for (mode, kinds, code, lifecycle, outcome) in [
        ("missing", vec!["cv"], "opencode_unavailable", "", ""),
        ("failure", vec!["cv"], "invalid", "failed", "process_failed"),
        (
            "incomplete",
            vec!["cv"],
            "invalid",
            "incomplete",
            "incomplete_output",
        ),
        (
            "documents_malformed",
            vec!["cv"],
            "invalid",
            "failed",
            "malformed_output",
        ),
        (
            "documents_wrong_kind",
            vec!["cv"],
            "invalid",
            "failed",
            "invalid_documents",
        ),
        (
            "documents_missing_kind",
            vec!["cv", "cover_letter"],
            "invalid",
            "failed",
            "invalid_documents",
        ),
        (
            "documents_extra_kind",
            vec!["cv"],
            "invalid",
            "failed",
            "invalid_documents",
        ),
        (
            "documents_cancelled",
            vec!["cv"],
            "cancelled",
            "cancelled",
            "cancelled",
        ),
        (
            "documents_provider_error",
            vec!["cv"],
            "provider_error",
            "failed",
            "provider_error",
        ),
        (
            "documents_unavailable",
            vec!["cv"],
            "opencode_unavailable",
            "failed",
            "unavailable",
        ),
        (
            "documents_incompatible_version",
            vec!["cv"],
            "opencode_unavailable",
            "failed",
            "incompatible_version",
        ),
    ] {
        let mut request = evaluation.map_or_else(direct, |evaluation| generate(evaluation, true));
        request["request"]["kinds"] = json!(kinds);
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        let disk = session_tests::disk(fixture._root.path());
        let error = fixture.call(command, request).unwrap_err();
        assert_eq!(error["code"], code, "{command}, {mode}: {error}");
        let message = match (mode, code, evaluation.is_some()) {
            ("missing", _, _) => "OpenCode test adapter.",
            (_, "cancelled", true) => "Document generation was cancelled. Existing content remains unchanged.",
            (_, "cancelled", false) => "Document generation was cancelled. No documents were generated.",
            (_, "opencode_unavailable", true) => "OpenCode could not be reached. Check its readiness in Settings, then retry; existing documents and edits are preserved.",
            (_, "opencode_unavailable", false) => "OpenCode could not be reached. Check its readiness in Settings, then retry.",
            (_, "provider_error", true) => "The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry; existing documents and edits are preserved.",
            (_, "provider_error", false) => "The OpenCode provider failed (for example quota exceeded or model unavailable). Check the resolved model and billing, then retry.",
            (_, "invalid", true) => "Generated Documents could not be validated. Keep existing content and retry generation from the accepted Evaluation.",
            (_, "invalid", false) => "Generated documents could not be validated. Retry generation from the posting and sources.",
            _ => unreachable!(),
        };
        assert_eq!(error["message"], message);
        assert!(!error.to_string().contains("PRIVATE"));
        assert!(std::fs::read_dir(&fixture.config.working_directory)
            .unwrap()
            .next()
            .is_none());
        assert_eq!(
            session_tests::disk(fixture._root.path()),
            disk,
            "execution must not write inputs or durable draft history"
        );
        if let Some(prior) = &before {
            if mode == "missing" {
                assert_eq!(
                    fixture
                        .call("load_evaluation", json!({"evaluation_id": prior["id"]}))
                        .unwrap(),
                    *prior
                );
            } else {
                before = Some(assert_rejected_generation(
                    fixture, prior, lifecycle, outcome,
                ));
            }
        }
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
    assert!(fixture.take_events().is_empty());
}

#[test]
fn direct_document_execution_classifies_outcomes_and_releases_ownership() {
    document_execution_outcomes(&Fixture::new(), None);
}

#[test]
fn postgres_document_execution_classifies_outcomes_without_changing_saved_content() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    fixture.take_events();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# Saved user edits"}),
        )
        .unwrap();
    document_execution_outcomes(&fixture, Some(&accepted));
    let before = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    document_execution_outcomes(&fixture, None);
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        before,
        "direct outcomes stay ephemeral even with connected PostgreSQL"
    );
}

fn pending(
    window: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    command: &'static str,
    body: Value,
) -> std::thread::JoinHandle<Result<Value, Value>> {
    let window = window.clone();
    std::thread::spawn(move || session_tests::call(&window, command, body))
}

#[test]
fn guarded_commands_exclude_active_work_but_recalculation_remains_unguarded() {
    let fixture = Fixture::new();
    let call = |cmd, body| fixture.call(cmd, body);
    let accepted = call("start_evaluation", submit()).unwrap();
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(&fixture.window, "generate_documents_direct", direct());
    gate.wait();
    for (command, body) in [
        ("start_evaluation", submit()),
        (
            "retry_evaluation",
            json!({"evaluation_id": accepted["id"], "prior_run_id": accepted["reportRunId"],
            "timeout_ms": null, "on_event": "__CHANNEL__:2"}),
        ),
        ("generate_documents_direct", direct()),
        (
            "generate_documents",
            json!({"request": {"evaluationId": "1", "kinds": ["cv"], "replaceExisting": false, "generator": "opencode"}}),
        ),
    ] {
        assert_eq!(
            call(command, body).unwrap_err()["code"],
            "conflict",
            "{command}"
        );
    }
    let recalculated = call("recalculate_evaluation", json!({"evaluation_id": accepted["id"],
        "prior_run_id": accepted["reportRunId"], "confirmations": [{"criterionIndex": 0, "verdict": "have"}]})).unwrap();
    assert_eq!(recalculated["acceptedReport"]["score"], 100);
    assert_eq!(
        call("cancel_active_evaluation", json!({})).unwrap(),
        Value::Null
    );
    assert_eq!(
        call("cancel_active_evaluation", json!({})).unwrap(),
        Value::Null
    );
    assert_eq!(
        call("start_evaluation", submit()).unwrap_err()["code"],
        "conflict"
    );
    gate.open();
    assert_eq!(generation.join().unwrap().unwrap_err()["code"], "cancelled");
    assert_eq!(
        call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(),
        recalculated
    );
    assert_eq!(
        call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    assert_eq!(
        call("cancel_active_evaluation", json!({})).unwrap_err()["code"],
        "not_found"
    );
}

#[test]
fn document_acceptance_keeps_exclusion_until_cleanup_settles() {
    let fixture = Fixture::new();
    let call = |cmd, body| fixture.call(cmd, body);
    let gate = Gate::new(&fixture.config, Phase::Accepting);
    let generation = pending(&fixture.window, "generate_documents_direct", direct());
    gate.wait();
    assert_eq!(
        call("cancel_active_evaluation", json!({})).unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        call("generate_documents_direct", direct()).unwrap_err()["code"],
        "conflict",
        "non-cancellable acceptance must still own cleanup"
    );
    gate.open();
    assert_eq!(
        generation.join().unwrap().unwrap()["documents"][0]["kind"],
        "cv"
    );
    assert_eq!(
        call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
}

#[test]
fn cancellation_after_valid_evaluation_output_discards_start_and_retry_results() {
    let fixture = Fixture::new();
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    for (command, request) in [
        ("start_evaluation", submit()),
        ("retry_evaluation", retry(&accepted)),
    ] {
        let gate = Gate::new(&fixture.config, Phase::OutputReady);
        let operation = pending(&fixture.window, command, request);
        gate.wait();
        fixture.call("cancel_active_evaluation", json!({})).unwrap();
        assert_eq!(
            fixture
                .call("generate_documents_direct", direct())
                .unwrap_err()["code"],
            "conflict"
        );
        gate.open();
        let result = operation.join().unwrap().unwrap();
        assert_eq!(
            result["runs"].as_array().unwrap().last().unwrap()["lifecycle"],
            "cancelled"
        );
        let events = fixture.app.state::<Events>();
        let events = events.0.lock().unwrap();
        let terminal = events
            .iter()
            .rev()
            .find(|event| event["type"] == "finished")
            .unwrap();
        assert_eq!(terminal["lifecycle"], "cancelled");
        assert!(
            terminal["report"].is_null(),
            "late reports must not leak through terminal events"
        );
        drop(events);
        if command == "start_evaluation" {
            assert_eq!(result["lifecycle"], "cancelled");
            assert!(result["acceptedReport"].is_null() && result["reportRunId"].is_null());
        } else {
            assert_eq!(result["acceptedReport"], accepted["acceptedReport"]);
            assert_eq!(result["reportRunId"], accepted["reportRunId"]);
            assert_eq!(result["runs"][0], accepted["runs"][0]);
        }
        assert_eq!(
            fixture
                .call("load_evaluation", json!({"evaluation_id": result["id"]}))
                .unwrap(),
            result
        );
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
}

#[test]
fn validation_and_execution_failures_release_each_guarded_command() {
    let fixture = Fixture::new();
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let outside = fixture._root.path().join("PRIVATE-path.md");
    std::fs::write(&outside, "PRIVATE content").unwrap();
    let mut denied = submit();
    denied["paths"] = json!([outside]);
    let invalid_retry = json!({"evaluation_id": accepted["id"], "prior_run_id": "another-run",
        "timeout_ms": null, "on_event": "__CHANNEL__:1"});
    for (command, request, code) in [
        ("start_evaluation", denied, "denied"),
        ("retry_evaluation", invalid_retry, "conflict"),
        (
            "retry_evaluation",
            json!({"evaluation_id": "session-expired", "prior_run_id": "old-run",
            "timeout_ms": null, "on_event": "__CHANNEL__:1"}),
            "not_found",
        ),
        (
            "generate_documents",
            generate(&json!({"id": "1"}), false),
            "missing",
        ),
        // Posting validation succeeds, but the complete document prompt exceeds the adapter bound.
        (
            "generate_documents_direct",
            json!({"request": {"posting": "x".repeat(1024 * 1024),
            "paths": [], "kinds": ["cv"], "generator": "opencode"}}),
            "invalid",
        ),
    ] {
        let error = fixture.call(command, request).unwrap_err();
        assert_eq!(error["code"], code, "{command}: {error}");
        assert!(!error.to_string().contains("PRIVATE"));
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
    for mode in ["failure", "incomplete"] {
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        assert_eq!(
            fixture
                .call("generate_documents_direct", direct())
                .unwrap_err()["code"],
            "invalid"
        );
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
        std::env::set_var("JOBFINDER_FAKE_JEV", mode);
        for (command, request) in [
            ("start_evaluation", submit()),
            ("retry_evaluation", retry(&accepted)),
        ] {
            let result = fixture.call(command, request).unwrap();
            let expected = if mode == "failure" {
                "failed"
            } else {
                "incomplete"
            };
            assert_eq!(
                result["runs"].as_array().unwrap().last().unwrap()["lifecycle"],
                expected
            );
            assert_eq!(
                fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]
                    ["kind"],
                "cv"
            );
        }
    }
}

#[cfg(windows)]
fn lock_frozen_snapshot(config: &Config) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let frozen = std::fs::read_dir(&config.working_directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .expect("frozen materialization");
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(frozen.join("snapshot-0.bin"))
        .unwrap()
}

#[cfg(windows)]
#[test]
fn cleanup_failure_settles_before_a_subsequent_direct_operation_can_start() {
    let fixture = Fixture::new();
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    let mut request = direct();
    request["request"]["paths"] = json!([source]);
    let gate = Gate::new(&fixture.config, Phase::Accepting);
    let generation = pending(&fixture.window, "generate_documents_direct", request);
    gate.wait();
    let locked = lock_frozen_snapshot(&fixture.config);
    assert_eq!(
        fixture
            .call("generate_documents_direct", direct())
            .unwrap_err()["code"],
        "conflict"
    );
    gate.open();
    let error = generation.join().unwrap().unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert_eq!(error["message"], "The document operation could not complete. Verify the working directory is writable and has available disk space, then retry.");
    drop(locked);
    // Keep the next command actually active while the failed command and its resources are dropped.
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let next = pending(&fixture.window, "generate_documents_direct", direct());
    gate.wait();
    assert_eq!(
        fixture.call("start_evaluation", submit()).unwrap_err()["code"],
        "conflict"
    );
    fixture.call("cancel_active_evaluation", json!({})).unwrap();
    gate.open();
    assert_eq!(next.join().unwrap().unwrap_err()["code"], "cancelled");
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    assert_eq!(std::fs::read(source).unwrap(), b"Rust systems experience");
}

#[test]
fn postgres_evaluation_owns_the_slot_while_terminal_persistence_is_blocked() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(
        sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
            .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&mut *transaction),
    )
    .unwrap();
    let gate = Gate::new(&fixture.config, Phase::Accepting);
    let operation = pending(&fixture.window, "retry_evaluation", retry(&accepted));
    gate.wait();
    gate.open();
    database.wait_for_blocked_write();
    assert_eq!(
        fixture
            .call("cancel_active_evaluation", json!({}))
            .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        fixture
            .call("generate_documents_direct", direct())
            .unwrap_err()["code"],
        "conflict"
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        accepted
    );
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let result = operation.join().unwrap().unwrap();
    assert_eq!(result["runs"].as_array().unwrap().len(), 2);
    assert_eq!(result["acceptedReport"], accepted["acceptedReport"]);
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    database.sql("CREATE FUNCTION reject_test_run() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE database detail'; END $$; CREATE TRIGGER reject_test_run BEFORE INSERT ON runs FOR EACH ROW EXECUTE FUNCTION reject_test_run()");
    let error = fixture
        .call("retry_evaluation", retry(&accepted))
        .unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert!(!error.to_string().contains("PRIVATE"));
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        result
    );
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    database.sql("DROP TRIGGER reject_test_run ON runs; DROP FUNCTION reject_test_run()");
    assert_eq!(
        fixture.call("retry_evaluation", retry(&accepted)).unwrap()["runs"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn postgres_terminal_events_follow_recording_and_are_absent_on_rollback() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    fixture.app.state::<Events>().0.lock().unwrap().clear();
    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(
        sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
            .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&mut *transaction),
    )
    .unwrap();
    let operation = pending(&fixture.window, "retry_evaluation", retry(&accepted));
    database.wait_for_blocked_write();
    let events = fixture.app.state::<Events>().0.lock().unwrap().clone();
    let before_commit = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let retained = operation.join().unwrap().unwrap();
    assert_eq!(events.first().unwrap()["type"], "started");
    assert!(
        events.iter().all(|event| event["type"] != "finished"),
        "no terminal event may announce an uncommitted Run: {events:?}"
    );
    assert_eq!(
        before_commit, accepted,
        "the pending Run must not be visible before commit"
    );
    assert_eq!(retained["runs"].as_array().unwrap().len(), 2);
    let events = fixture.app.state::<Events>().0.lock().unwrap().clone();
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "finished")
            .count(),
        1
    );
    assert_eq!(events.last().unwrap()["lifecycle"], "completed");
    assert_eq!(events.last().unwrap()["report"], retained["acceptedReport"]);

    // Fail after the Run insert, while recording its diagnostics in the same transaction.
    database.sql("CREATE FUNCTION reject_test_diagnostic() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE database detail'; END $$; CREATE TRIGGER reject_test_diagnostic BEFORE INSERT ON diagnostics FOR EACH ROW EXECUTE FUNCTION reject_test_diagnostic()");
    fixture.app.state::<Events>().0.lock().unwrap().clear();
    let error = fixture
        .call("retry_evaluation", retry(&accepted))
        .unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert!(!error.to_string().contains("PRIVATE"));
    let events = fixture.app.state::<Events>().0.lock().unwrap().clone();
    assert_eq!(events.first().unwrap()["type"], "started");
    assert!(
        events.iter().all(|event| event["type"] != "finished"),
        "rolled-back Runs must not have a terminal announcement: {events:?}"
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        retained
    );
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
}

#[test]
fn postgres_first_acceptance_selects_its_producing_run_not_older_completed_activity() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let created = fixture.call("create_evaluation", submit()).unwrap();
    let older = fixture.call("persist_run", json!({"request": {
        "evaluationId": created["id"], "priorRunId": null,
        "prompt": "Older completed activity without an accepted report",
        "promptVersion": evaluation::PROMPT_VERSION, "contractVersion": evaluation::CONTRACT_VERSION,
        "model": "older-model", "effort": "structured-decision", "lifecycle": "completed",
    }})).unwrap();
    let result = fixture
        .call(
            "retry_evaluation",
            json!({
                "evaluation_id": created["id"], "prior_run_id": older["id"],
                "timeout_ms": null, "on_event": "__CHANNEL__:2",
            }),
        )
        .unwrap();
    assert_eq!(result["lifecycle"], "accepted");
    assert_eq!(result["reportRunId"], result["runs"][1]["id"],
        "first acceptance must record its actual producing Run, not use the legacy earliest-Run fallback");
    assert_ne!(result["reportRunId"], older["id"]);
    assert_eq!(result["runs"][1]["priorRunId"], older["id"]);
    assert_eq!(result["runs"][1]["model"], "fake-jev");
    assert_eq!(result["runs"][0], older);
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": created["id"]}))
            .unwrap(),
        result
    );
    let events = fixture.app.state::<Events>().0.lock().unwrap().clone();
    assert_eq!(events.last().unwrap()["report"], result["acceptedReport"]);
}

#[test]
fn postgres_commit_failure_rolls_back_first_acceptance_for_start_and_retry() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    let mut request = submit();
    request["paths"] = json!([source]);
    // A deferred failure runs at COMMIT, after the Run, diagnostics and acceptance write.
    database.sql("CREATE FUNCTION reject_test_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE commit detail'; END $$; CREATE CONSTRAINT TRIGGER reject_test_commit AFTER UPDATE ON evaluations DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.accepted_report IS NOT NULL) EXECUTE FUNCTION reject_test_commit()");
    let error = fixture
        .call("start_evaluation", request.clone())
        .unwrap_err();
    assert_eq!(
        error,
        json!({"code": "unavailable", "message": "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry."})
    );
    let events = fixture.take_events();
    assert_eq!(events.first().unwrap()["type"], "started");
    assert!(events.iter().all(|event| event["type"] != "finished"));
    let history = fixture.call("list_evaluations", json!({})).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 1);
    let submitted = fixture
        .call(
            "load_evaluation",
            json!({"evaluation_id": history[0]["id"]}),
        )
        .unwrap();
    assert_eq!(submitted["lifecycle"], "submitted");
    assert!(submitted["acceptedReport"].is_null() && submitted["reportRunId"].is_null());
    assert_eq!(submitted["runs"], json!([]));
    assert_eq!(
        submitted["snapshots"][0]["content"],
        json!(b"Rust systems experience")
    );
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );

    let prior = fixture.call("persist_run", json!({"request": {
        "evaluationId": submitted["id"], "priorRunId": null, "prompt": "Earlier unsuccessful Run",
        "promptVersion": evaluation::PROMPT_VERSION, "contractVersion": evaluation::CONTRACT_VERSION,
        "model": "unresolved", "effort": "structured-decision", "lifecycle": "failed",
    }})).unwrap();
    let before = fixture
        .call("load_evaluation", json!({"evaluation_id": submitted["id"]}))
        .unwrap();
    let request = json!({"evaluation_id": submitted["id"], "prior_run_id": prior["id"],
        "timeout_ms": null, "on_event": "__CHANNEL__:2"});
    assert_eq!(
        fixture
            .call("retry_evaluation", request.clone())
            .unwrap_err(),
        error
    );
    assert!(fixture
        .take_events()
        .iter()
        .all(|event| event["type"] != "finished"));
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": submitted["id"]}))
            .unwrap(),
        before,
        "neither the new Run/diagnostics nor first report/provenance may survive failed COMMIT"
    );
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    database
        .sql("DROP TRIGGER reject_test_commit ON evaluations; DROP FUNCTION reject_test_commit()");
    let recovered = fixture.call("retry_evaluation", request).unwrap();
    assert_eq!(recovered["acceptedReport"]["score"], 100);
    assert_eq!(recovered["reportRunId"], recovered["runs"][1]["id"]);
    assert_eq!(recovered["runs"][0], prior);
    assert!(!recovered["runs"][1]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        fixture.take_events().last().unwrap()["report"],
        recovered["acceptedReport"]
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": submitted["id"]}))
            .unwrap(),
        recovered
    );
    assert_eq!(std::fs::read(source).unwrap(), b"Rust systems experience");
}

#[test]
fn postgres_upgraded_history_composes_retry_confirmation_and_document_authoring() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::unmigrated(&mut fixture) else {
        return;
    };
    // Start with shipped schema/history before Provider provenance was added.
    // Production load must apply the remaining migration, not a test shortcut.
    let mut migrations = sqlx::migrate!("./migrations");
    migrations.migrations = migrations
        .iter()
        .filter(|migration| migration.version < 202610080010)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    tauri::async_runtime::block_on(migrations.run(&database.pool)).unwrap();
    let previously_applied: Vec<(i64, Vec<u8>)> = tauri::async_runtime::block_on(
        sqlx::query_as(
            "SELECT version, checksum FROM _sqlx_migrations WHERE success ORDER BY version",
        )
        .fetch_all(&database.pool),
    )
    .unwrap();
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "CHANGED_CAREER must not replace frozen history").unwrap();
    let original = json!({"score": 0, "recommendation": "Insufficient evidence", "criteria": [
        {"title": "Rust systems experience", "weight": 50, "status": "unknown", "rationale": "No evidence.", "evidence": []},
        {"title": "German B2", "weight": 50, "status": "unknown", "rationale": "No evidence.", "evidence": []}
    ], "strengths": [], "gaps": [], "uncertainty": ["Rust systems experience", "German B2"],
        "conflicts": [], "actions": [], "sources": []});
    let mut corrected = original.clone();
    corrected["score"] = json!(25);
    corrected["recommendation"] = json!("Weak match");
    corrected["criteria"][0]["status"] = json!("partially_meets");
    corrected["criteria"][0]["qualification"] =
        json!({"source": "confirmed_by_you", "verdict": "partially_have"});
    corrected["uncertainty"] = json!(["German B2"]);
    let (evaluation_id, original_run, corrected_run) = tauri::async_runtime::block_on(async {
        let mut tx = database.pool.begin().await.unwrap();
        let id: i64 = sqlx::query_scalar("INSERT INTO evaluations (posting, lifecycle, accepted_report) VALUES ($1, 'accepted', $2) RETURNING id")
            .bind("Requirements:\nRust systems experience\nGerman B2").bind(sqlx::types::Json(&original)).fetch_one(&mut *tx).await.unwrap();
        let frozen = b"FROZEN_CAREER Rust systems experience";
        sqlx::query("INSERT INTO source_snapshots (evaluation_id, position, source_path, content, byte_length) VALUES ($1, 0, $2, $3, $4)")
            .bind(id).bind(source.to_str().unwrap()).bind(frozen.as_slice()).bind(frozen.len() as i64).execute(&mut *tx).await.unwrap();
        let run: i64 = sqlx::query_scalar("INSERT INTO runs (evaluation_id, prompt, prompt_version, contract_version, model, effort, lifecycle) VALUES ($1, 'Legacy Evaluation', 'evaluation.jev.v2', 'jobfinder.jev.v1', 'legacy-jev', 'structured-decision', 'completed') RETURNING id")
            .bind(id).fetch_one(&mut *tx).await.unwrap();
        let correction: i64 = sqlx::query_scalar("INSERT INTO runs (evaluation_id, prior_run_id, prompt, prompt_version, contract_version, model, effort, lifecycle) VALUES ($1, $2, 'Legacy Confirmation', 'evaluation.jev.v2', 'jobfinder.jev.v1', 'jobfinder.local', 'user-confirmation', 'completed') RETURNING id")
            .bind(id).bind(run).fetch_one(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO recalculated_reports (evaluation_id, run_id, report) VALUES ($1, $2, $3)",
        )
        .bind(id)
        .bind(correction)
        .bind(sqlx::types::Json(&corrected))
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO diagnostics (evaluation_id, run_id, position, kind, content) VALUES ($1, $2, 0, 'confirmations', $3)")
            .bind(id).bind(correction).bind(br#"[{"criterionIndex":0,"verdict":"partially_have"}]"#.as_slice()).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO generated_documents (evaluation_id, kind, generated_content, content) VALUES ($1, 'cv', '# Legacy generated CV', '# Legacy saved edits')")
            .bind(id).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO remembered_qualifications (normalized_statement, verdict) VALUES ('rust systems experience', 'partially_have')")
            .execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE evaluations SET inputs_sealed = TRUE WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        (id.to_string(), run.to_string(), correction.to_string())
    });
    // A pre-refactor saved selection/custom recipient is loaded, not replaced by defaults.
    let mut legacy_config = serde_json::to_value(&fixture.config).unwrap();
    legacy_config["decisionProvider"] = json!("clef-omni");
    legacy_config["decisionEndpoint"] =
        json!("https://saved-recipient.example/v1/systemone?tenant=legacy");
    legacy_config
        .as_object_mut()
        .unwrap()
        .remove("communityConsentEndpoint");
    let config_path = fixture._root.path().join("app/config.json");
    let config_bytes = serde_json::to_vec(&legacy_config).unwrap();
    std::fs::write(&config_path, &config_bytes).unwrap();
    let config = fixture.call("load_config", json!({})).unwrap();
    assert_eq!(config["diagnostic"]["status"], "ready");
    for field in [
        "decisionProvider",
        "decisionEndpoint",
        "dbName",
        "repository",
    ] {
        assert_eq!(config["config"][field], legacy_config[field]);
    }
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": evaluation_id}))
        .unwrap();
    assert_eq!(loaded["acceptedReport"], corrected);
    assert_eq!(loaded["reportRunId"], corrected_run);
    assert!(loaded["documents"][0]["generationRunId"].is_null());
    for run in loaded["runs"].as_array().unwrap() {
        assert_eq!(run["purpose"], "evaluation");
        assert_eq!(
            run["provider"], "jev",
            "migration defaults do not reinterpret historical recipients"
        );
        assert!(run["durationMs"].is_null() && run["stageTimings"].is_null());
    }
    assert_eq!(
        std::fs::read(&config_path).unwrap(),
        config_bytes,
        "reading v2 settings must not rewrite them"
    );
    // Migration checksums/history are infrastructure assertions; all workflow reads use IPC.
    let applied: Vec<(i64, Vec<u8>)> = tauri::async_runtime::block_on(
        sqlx::query_as(
            "SELECT version, checksum FROM _sqlx_migrations WHERE success ORDER BY version",
        )
        .fetch_all(&database.pool),
    )
    .unwrap();
    assert_eq!(
        &applied[..9],
        previously_applied.as_slice(),
        "upgrade must retain applied migration checksums"
    );
    assert_eq!(
        applied[9..]
            .iter()
            .map(|(version, _)| *version)
            .collect::<Vec<_>>(),
        [202610080010, 202611240011],
    );

    // Manually switch and save the current Provider; retry must use frozen bytes.
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    let (endpoint, server) = tauri::async_runtime::block_on(jev::tests::provider_contract_fixture(
        "upgrade-current-model",
    ));
    fixture.config.decision_provider = "local".into();
    fixture.config.decision_endpoint = format!("{endpoint}?tenant=upgrade");
    fixture.save_config();
    let retried = fixture.call("retry_evaluation", retry(&loaded)).unwrap();
    let terminal = assert_terminal_record(&fixture, &retried, "completed", "completed");
    assert_ne!(terminal["report"], corrected);
    for field in [
        "posting",
        "snapshots",
        "acceptedReport",
        "reportRunId",
        "documents",
    ] {
        assert_eq!(retried[field], loaded[field]);
    }
    assert_eq!(
        &retried["runs"].as_array().unwrap()[..2],
        loaded["runs"].as_array().unwrap()
    );
    let current = &retried["runs"][2];
    assert_eq!(current["purpose"], "evaluation");
    assert_eq!(current["priorRunId"], corrected_run);
    assert_eq!(current["provider"], "local");
    assert_eq!(current["endpoint"], fixture.config.decision_endpoint);
    assert_eq!(current["model"], "upgrade-current-model");
    let requests = tauri::async_runtime::block_on(server).unwrap();
    assert!(requests.iter().all(|request| request
        .starts_with("POST /v1/systemone?tenant=upgrade ")
        && !request.contains("CHANGED_CAREER")));
    assert!(requests
        .iter()
        .any(|request| request.contains("FROZEN_CAREER")));
    std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
    let failed = fixture.call("retry_evaluation", retry(&retried)).unwrap();
    assert_terminal_record(&fixture, &failed, "failed", "unavailable");
    assert_eq!(failed["acceptedReport"], corrected);
    assert_eq!(failed["reportRunId"], corrected_run);

    let recalculated = fixture
        .call(
            "recalculate_evaluation",
            recalculate(&failed, json!([{"criterionIndex": 1, "verdict": "have"}])),
        )
        .unwrap();
    assert_eq!(recalculated["acceptedReport"]["score"], 75);
    assert_eq!(
        recalculated["acceptedReport"]["criteria"][0]["qualification"]["verdict"],
        "partially_have"
    );
    let producer = &recalculated["runs"][4];
    assert_eq!(producer["id"], recalculated["reportRunId"]);
    assert_eq!(producer["priorRunId"], corrected_run);
    assert_eq!(producer["purpose"], "evaluation");
    assert_eq!(producer["effort"], "user-confirmation");
    let letter = fixture
        .call(
            "generate_documents",
            json!({"request": {
                "evaluationId": evaluation_id, "kinds": ["cover_letter"], "replaceExisting": false, "generator": "opencode",
            }}),
        )
        .unwrap();
    assert!(!letter[0]["generationRunId"].is_null());
    assert_eq!(
        fixture
            .call("generate_documents", generate(&loaded, false))
            .unwrap_err()["code"],
        "document_exists"
    );
    let mut replacement = generate(&loaded, true);
    replacement["request"]["kinds"] = json!(["cv", "cover_letter"]);
    let replaced = fixture.call("generate_documents", replacement).unwrap();
    assert_eq!(
        replaced[0]["generationRunId"],
        replaced[1]["generationRunId"]
    );
    assert_ne!(replaced[0]["generationRunId"], letter[0]["generationRunId"]);
    let cv = replaced
        .as_array()
        .unwrap()
        .iter()
        .find(|document| document["kind"] == "cv")
        .unwrap();
    assert_eq!(cv["id"], loaded["documents"][0]["id"]);
    let edited = fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": evaluation_id,
        "documentId": cv["id"], "content": "# Upgraded saved edit"}),
        )
        .unwrap();
    assert_eq!(edited["generationRunId"], cv["generationRunId"]);
    assert_eq!(edited["generatedContent"], cv["generatedContent"]);
    let final_state = fixture
        .call("load_evaluation", json!({"evaluation_id": evaluation_id}))
        .unwrap();
    assert_eq!(
        final_state["acceptedReport"],
        recalculated["acceptedReport"]
    );
    assert_eq!(final_state["reportRunId"], producer["id"]);
    assert_eq!(
        final_state["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|document| document["kind"] == "cv")
            .unwrap(),
        &edited
    );
    for run in &final_state["runs"].as_array().unwrap()[5..] {
        assert_eq!(run["purpose"], "document_generation");
        assert_eq!(run["priorRunId"], producer["id"]);
        assert_eq!(run["provider"], "opencode");
        assert_eq!(
            fixture
                .call(
                    "retry_evaluation",
                    json!({"evaluation_id": evaluation_id,
            "prior_run_id": run["id"], "timeout_ms": null, "on_event": "__CHANNEL__:2"})
                )
                .unwrap_err()["code"],
            "conflict"
        );
    }
    // The existing public sealed-report reader also retains both old versions.
    for (run, expected) in [(&original_run, &original), (&corrected_run, &corrected)] {
        assert_eq!(
            tauri::async_runtime::block_on(storage::load_run_report(
                &database.pool,
                &evaluation_id,
                run
            ))
            .unwrap()
            .as_ref(),
            Some(expected)
        );
    }
    let restarted = app(fixture._root.path());
    let window = tauri::WebviewWindowBuilder::new(&restarted, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        session_tests::call(
            &window,
            "load_evaluation",
            json!({"evaluation_id": evaluation_id})
        )
        .unwrap(),
        final_state
    );
    assert_eq!(
        tauri::async_runtime::block_on(
            sqlx::query_as::<_, (i64, Vec<u8>)>(
                "SELECT version, checksum FROM _sqlx_migrations WHERE success ORDER BY version"
            )
            .fetch_all(&database.pool)
        )
        .unwrap(),
        applied,
        "repeated production connections must not rewrite migration history"
    );
    // A checksum mismatch must block storage, not silently enter Session mode or repair metadata.
    database.sql(
        "UPDATE _sqlx_migrations SET checksum = decode('00', 'hex') WHERE version = 202610080010",
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": evaluation_id}))
            .unwrap_err()["code"],
        "migration"
    );
    tauri::async_runtime::block_on(
        sqlx::query("UPDATE _sqlx_migrations SET checksum = $1 WHERE version = 202610080010")
            .bind(&applied[9].1)
            .execute(&database.pool),
    )
    .unwrap();
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": evaluation_id}))
            .unwrap(),
        final_state
    );
}

#[test]
fn postgres_legacy_acceptance_keeps_its_existing_provenance_fallbacks() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    fixture.take_events();
    for has_completed_run in [true, false] {
        let legacy = fixture.call("create_evaluation", submit()).unwrap();
        let mut older = Value::Null;
        if has_completed_run {
            older = fixture.call("persist_run", json!({"request": {
                "evaluationId": legacy["id"], "priorRunId": null, "prompt": "Legacy completed Run",
                "promptVersion": "evaluation.jev.v2", "contractVersion": evaluation::CONTRACT_VERSION,
                "model": "legacy-model", "effort": "structured-decision", "lifecycle": "completed",
            }})).unwrap();
        }
        // Seed the old persisted shape: a sealed report with no explicit accepted_run_id.
        // Verify it only through the production load/retry commands, not SQL reads.
        tauri::async_runtime::block_on(
            sqlx::query(
                "UPDATE evaluations SET lifecycle = 'accepted', accepted_report = $1 WHERE id = $2",
            )
            .bind(sqlx::types::Json(accepted["acceptedReport"].clone()))
            .bind(legacy["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&database.pool),
        )
        .unwrap();
        tauri::async_runtime::block_on(sqlx::query("INSERT INTO generated_documents (evaluation_id, kind, generated_content, content) VALUES ($1, 'cv', 'Legacy generated CV', 'Legacy saved edits')")
            .bind(legacy["id"].as_str().unwrap().parse::<i64>().unwrap()).execute(&database.pool)).unwrap();
        let loaded = fixture
            .call("load_evaluation", json!({"evaluation_id": legacy["id"]}))
            .unwrap();
        assert_eq!(loaded["acceptedReport"], accepted["acceptedReport"]);
        assert!(
            loaded["documents"][0]["generationRunId"].is_null(),
            "legacy document provenance stays unknown"
        );
        let edited = fixture
            .call(
                "save_generated_document",
                json!({"evaluationId": legacy["id"],
            "documentId": loaded["documents"][0]["id"], "content": "New edit to legacy CV"}),
            )
            .unwrap();
        assert!(edited["generationRunId"].is_null());
        assert_eq!(edited["generatedContent"], "Legacy generated CV");
        if has_completed_run {
            assert_eq!(older["purpose"], "evaluation");
            assert!(older["durationMs"].is_null() && older["stageTimings"].is_null());
            assert_eq!(loaded["reportRunId"], older["id"]);
            assert_eq!(loaded["runs"][0], older);
            std::env::set_var("JOBFINDER_FAKE_JEV", "failure");
            let retried = fixture.call("retry_evaluation", retry(&loaded)).unwrap();
            assert_eq!(retried["acceptedReport"], loaded["acceptedReport"]);
            assert_eq!(retried["reportRunId"], older["id"]);
            assert_eq!(retried["runs"][0], older);
            assert_terminal_record(&fixture, &retried, "failed", "unavailable");
        } else {
            assert!(
                loaded["reportRunId"].is_null(),
                "unknown legacy provenance must stay unknown"
            );
            assert_eq!(loaded["runs"], json!([]));
            assert_eq!(
                fixture
                    .call("generate_documents", generate(&loaded, true))
                    .unwrap_err()["code"],
                "conflict",
                "new generation cannot invent a missing report producer"
            );
            let reloaded = fixture
                .call("load_evaluation", json!({"evaluation_id": legacy["id"]}))
                .unwrap();
            assert_eq!(reloaded["runs"], json!([]));
            assert_eq!(reloaded["documents"][0], edited);
        }
    }
}

#[test]
fn postgres_failed_generation_retains_safe_terminal_history_without_replacing_edits() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# Keep my saved edit"}),
        )
        .unwrap();
    let before = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_provider_error");
    let error = fixture
        .call("generate_documents", generate(&accepted, true))
        .unwrap_err();
    assert_eq!(error["code"], "provider_error");
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    assert_eq!(loaded["documents"], before["documents"]);
    assert_eq!(loaded["acceptedReport"], before["acceptedReport"]);
    assert_eq!(loaded["reportRunId"], before["reportRunId"]);
    assert_eq!(
        &loaded["runs"].as_array().unwrap()[..2],
        before["runs"].as_array().unwrap()
    );
    assert_eq!(
        loaded["runs"].as_array().unwrap().len(),
        3,
        "executed failures must remain inspectable"
    );
    let failed = &loaded["runs"][2];
    assert_eq!(failed["purpose"], "document_generation");
    assert_eq!(failed["lifecycle"], "failed");
    assert_eq!(failed["priorRunId"], accepted["reportRunId"]);
    assert_eq!(failed["provider"], "opencode");
    assert_eq!(failed["endpoint"], "unknown");
    assert_eq!(failed["model"], "unresolved");
    assert!(failed["durationMs"].as_i64().unwrap() >= 0);
    assert!(failed["stageTimings"].is_object());
    assert_eq!(failed["diagnostics"][0]["kind"], "generation_outcome");
    let diagnostic: Value = serde_json::from_slice(
        &serde_json::from_value::<Vec<u8>>(failed["diagnostics"][0]["content"].clone()).unwrap(),
    )
    .unwrap();
    assert_eq!(diagnostic["outcome"], "provider_error");
    assert_eq!(diagnostic["code"], "provider_error");
    assert_eq!(diagnostic["message"], error["message"]);
    assert!(!String::from_utf8(
        serde_json::from_value::<Vec<u8>>(failed["diagnostics"][0]["content"].clone()).unwrap()
    )
    .unwrap()
    .contains("PRIVATE"));
    assert_eq!(
        fixture
            .call(
                "retry_evaluation",
                json!({"evaluation_id": accepted["id"],
        "prior_run_id": failed["id"], "timeout_ms": null, "on_event": "__CHANNEL__:2"})
            )
            .unwrap_err()["code"],
        "conflict"
    );
    let restarted = app(fixture._root.path());
    let window = tauri::WebviewWindowBuilder::new(&restarted, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        session_tests::call(
            &window,
            "load_evaluation",
            json!({"evaluation_id": accepted["id"]})
        )
        .unwrap(),
        loaded
    );
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
    assert_eq!(
        fixture
            .call("generate_documents", generate(&accepted, true))
            .unwrap()[0]["kind"],
        "cv"
    );
    assert_eq!(
        fixture.call("retry_evaluation", retry(&accepted)).unwrap()["lifecycle"],
        "accepted"
    );
}

#[test]
fn postgres_generation_cancellation_and_failures_preserve_saved_edits_and_release_ownership() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    let mut request = submit();
    request["paths"] = json!([source]);
    let accepted = fixture.call("start_evaluation", request).unwrap();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# User's saved edits"}),
        )
        .unwrap();
    let mut saved = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let unaccepted = fixture.call("create_evaluation", submit()).unwrap();
    for (request, code) in [
        (generate(&accepted, false), "document_exists"),
        (
            generate(&json!({"id": "9223372036854775807"}), false),
            "not_found",
        ),
        (generate(&unaccepted, false), "conflict"),
    ] {
        assert_eq!(
            fixture.call("generate_documents", request).unwrap_err()["code"],
            code
        );
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(
        &fixture.window,
        "generate_documents",
        generate(&accepted, true),
    );
    gate.wait();
    fixture.call("cancel_active_evaluation", json!({})).unwrap();
    let mut recording_lock = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(
        sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
            .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&mut *recording_lock),
    )
    .unwrap();
    gate.open();
    database.wait_for_blocked_write();
    assert_eq!(
        fixture
            .call("generate_documents_direct", direct())
            .unwrap_err()["code"],
        "conflict",
        "cancelled generation must retain ownership until terminal recording settles"
    );
    assert_eq!(
        fixture
            .call("cancel_active_evaluation", json!({}))
            .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap(),
        saved
    );
    tauri::async_runtime::block_on(recording_lock.commit()).unwrap();
    assert_eq!(generation.join().unwrap().unwrap_err()["code"], "cancelled");
    saved = assert_rejected_generation(&fixture, &saved, "cancelled", "cancelled");
    assert_eq!(
        saved["runs"].as_array().unwrap().last().unwrap()["model"],
        "fake-model",
        "retain observed metadata from discarded valid late output"
    );
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    for (mode, lifecycle, outcome) in [
        ("failure", "failed", "process_failed"),
        ("incomplete", "incomplete", "incomplete_output"),
    ] {
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        assert_eq!(
            fixture
                .call("generate_documents", generate(&accepted, true))
                .unwrap_err()["code"],
            "invalid"
        );
        saved = assert_rejected_generation(&fixture, &saved, lifecycle, outcome);
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
    #[cfg(windows)]
    {
        let gate = Gate::new(&fixture.config, Phase::Accepting);
        let generation = pending(
            &fixture.window,
            "generate_documents",
            generate(&accepted, true),
        );
        gate.wait();
        let locked = lock_frozen_snapshot(&fixture.config);
        assert_eq!(
            fixture
                .call("generate_documents_direct", direct())
                .unwrap_err()["code"],
            "conflict"
        );
        gate.open();
        assert_eq!(
            generation.join().unwrap().unwrap_err()["code"],
            "unavailable"
        );
        drop(locked);
        saved = assert_rejected_generation(&fixture, &saved, "failed", "cleanup_failed");
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
    // A genuine database error after generation must retain the saved content and free only this owner.
    database.sql("CREATE FUNCTION reject_test_document() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE database detail'; END $$; CREATE TRIGGER reject_test_document BEFORE INSERT ON generated_documents FOR EACH ROW EXECUTE FUNCTION reject_test_document()");
    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(
        sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
            .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&mut *transaction),
    )
    .unwrap();
    let generation = pending(
        &fixture.window,
        "generate_documents",
        generate(&accepted, true),
    );
    database.wait_for_blocked_write();
    assert_eq!(
        fixture
            .call("cancel_active_evaluation", json!({}))
            .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        fixture
            .call("generate_documents_direct", direct())
            .unwrap_err()["code"],
        "conflict"
    );
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let error = generation.join().unwrap().unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert!(!error.to_string().contains("PRIVATE"));
    assert_rejected_generation(&fixture, &saved, "failed", "persistence_failed");
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    database.sql("DROP TRIGGER reject_test_document ON generated_documents; DROP FUNCTION reject_test_document()");
    assert_eq!(
        fixture
            .call("generate_documents", generate(&accepted, true))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn postgres_report_change_queued_before_acceptance_rejects_initial_generation() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(
        &fixture.window,
        "generate_documents",
        json!({"request": {
            "evaluationId": accepted["id"], "kinds": ["cv", "cover_letter"], "replaceExisting": false, "generator": "opencode",
        }}),
    );
    gate.wait();
    let mut lock = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(
        sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
            .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap())
            .execute(&mut *lock),
    )
    .unwrap();
    // Queue recalculation first, then let generation wait behind it. Its locking
    // statement starts before the new report commits; the comparison must not.
    let recalculation = pending(
        &fixture.window,
        "recalculate_evaluation",
        recalculate(&accepted, json!([{"criterionIndex": 0, "verdict": "have"}])),
    );
    database.wait_for_blocked_write();
    gate.open();
    database.wait_for_blocked_writes(2);
    assert_eq!(
        fixture
            .call("generate_documents_direct", direct())
            .unwrap_err()["code"],
        "conflict"
    );
    tauri::async_runtime::block_on(lock.commit()).unwrap();
    let recalculated = recalculation.join().unwrap().unwrap();
    assert_eq!(generation.join().unwrap().unwrap_err()["code"], "conflict");
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    assert_eq!(loaded["documents"], json!([]));
    assert_eq!(loaded["acceptedReport"], recalculated["acceptedReport"]);
    assert_eq!(loaded["reportRunId"], recalculated["reportRunId"]);
    assert_eq!(
        &loaded["runs"].as_array().unwrap()[..2],
        recalculated["runs"].as_array().unwrap()
    );
    assert_eq!(loaded["runs"].as_array().unwrap().len(), 3);
    assert_eq!(loaded["runs"][2]["lifecycle"], "failed");
    assert_eq!(loaded["runs"][2]["priorRunId"], accepted["reportRunId"]);
    let documents = fixture
        .call("generate_documents", generate(&recalculated, false))
        .unwrap();
    let recovered = fixture
        .call("retry_evaluation", retry(&recalculated))
        .unwrap();
    assert_eq!(documents[0]["generationRunId"], recovered["runs"][3]["id"]);
    assert_eq!(
        recovered["runs"][3]["priorRunId"],
        recalculated["reportRunId"]
    );
}

#[test]
fn postgres_lost_commit_acknowledgement_does_not_invent_a_failed_generation() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# Saved before lost acknowledgement"}),
        )
        .unwrap();
    let before = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let original = fixture.config.clone();
    let password = secrets::get(&secrets::database(&original))
        .unwrap()
        .unwrap();
    let armed = Arc::new(AtomicBool::new(false));
    let drop_ack = armed.clone();
    // A loopback wire proxy forwards the real database, but drops one COMMIT
    // acknowledgement AFTER PostgreSQL has committed. No storage mock or gate
    // pretends that a successful write rolled back.
    let (port, proxy) = tauri::async_runtime::block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let upstream = (original.db_host.clone(), original.db_port);
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    client = listener.accept() => {
                        let (client, _) = client.unwrap();
                        let upstream = upstream.clone();
                        let drop_ack = drop_ack.clone();
                        connections.spawn(async move {
                            let server = tokio::net::TcpStream::connect(upstream).await.unwrap();
                            let (mut client_read, mut client_write) = client.into_split();
                            let (mut server_read, mut server_write) = server.into_split();
                            let responses = async {
                                loop {
                                    let mut header = [0; 5];
                                    server_read.read_exact(&mut header).await?;
                                    let length = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
                                    assert!((4..=16 * 1024 * 1024).contains(&length));
                                    let mut body = vec![0; length - 4];
                                    server_read.read_exact(&mut body).await?;
                                    if header[0] == b'C' && body == b"COMMIT\0" && drop_ack.swap(false, Ordering::SeqCst) { break; }
                                    client_write.write_all(&header).await?;
                                    client_write.write_all(&body).await?;
                                }
                                Ok::<_, std::io::Error>(())
                            };
                            tokio::select! {
                                _ = tokio::io::copy(&mut client_read, &mut server_write) => {},
                                _ = responses => {},
                            }
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {},
                }
            }
        });
        (port, task)
    });
    struct Proxy(tokio::task::JoinHandle<()>);
    impl Drop for Proxy {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _proxy = Proxy(proxy);
    fixture.config.db_port = port;
    secrets::set(&secrets::database(&fixture.config), &password).unwrap();
    fixture.save_config();
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(
        &fixture.window,
        "generate_documents",
        generate(&accepted, true),
    );
    gate.wait();
    armed.store(true, Ordering::SeqCst);
    gate.open();
    assert_eq!(
        generation.join().unwrap().unwrap_err()["code"],
        "unavailable"
    );
    assert!(
        !armed.load(Ordering::SeqCst),
        "the proxy must actually drop a committed acknowledgement"
    );
    fixture.config = original;
    fixture.save_config();
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    assert_eq!(
        loaded["runs"].as_array().unwrap().len(),
        before["runs"].as_array().unwrap().len() + 1,
        "an unknown acknowledgement must not invent a second, failed terminal Run"
    );
    let completed = loaded["runs"].as_array().unwrap().last().unwrap();
    assert_eq!(completed["lifecycle"], "completed");
    assert_eq!(loaded["documents"][0]["generationRunId"], completed["id"]);
    assert_ne!(
        loaded["documents"][0]["generatedContent"],
        before["documents"][0]["generatedContent"]
    );
    assert_eq!(
        fixture.call("retry_evaluation", retry(&accepted)).unwrap()["lifecycle"],
        "accepted"
    );
}

#[test]
fn postgres_generation_outage_returns_no_acceptance_or_retained_history_claim() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let documents = fixture
        .call("generate_documents", generate(&accepted, false))
        .unwrap();
    fixture
        .call(
            "save_generated_document",
            json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# Saved before outage"}),
        )
        .unwrap();
    let before = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    for mode in ["success", "documents_provider_error"] {
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        let gate = Gate::new(&fixture.config, Phase::OutputReady);
        let generation = pending(
            &fixture.window,
            "generate_documents",
            generate(&accepted, true),
        );
        gate.wait();
        // Deny reconnects and terminate ONLY this disposable database's clients.
        tauri::async_runtime::block_on(async {
            sqlx::query(&format!(
                "ALTER DATABASE \"{}\" ALLOW_CONNECTIONS false",
                database.name
            ))
            .execute(&database.admin)
            .await
            .unwrap();
            sqlx::query(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = $1",
            )
            .bind(&database.name)
            .execute(&database.admin)
            .await
            .unwrap();
        });
        gate.open();
        let error = generation.join().unwrap().unwrap_err();
        assert_eq!(
            error,
            json!({"code": "unavailable", "message": "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry."})
        );
        tauri::async_runtime::block_on(
            sqlx::query(&format!(
                "ALTER DATABASE \"{}\" ALLOW_CONNECTIONS true",
                database.name
            ))
            .execute(&database.admin),
        )
        .unwrap();
        assert_eq!(
            fixture
                .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
                .unwrap(),
            before
        );
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        assert_eq!(
            fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
            "cv"
        );
    }
    assert_eq!(
        fixture
            .call("generate_documents", generate(&accepted, true))
            .unwrap()[0]["kind"],
        "cv"
    );
    assert_eq!(
        fixture.call("retry_evaluation", retry(&accepted)).unwrap()["lifecycle"],
        "accepted"
    );
}

#[test]
fn discarded_session_retry_cannot_recreate_work_and_releases_its_ownership() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let connected = fixture.config.clone();
    let durable = fixture.call("start_evaluation", submit()).unwrap();
    fixture
        .call(
            "remember_qualification",
            json!({"statement": "Rust systems experience", "verdict": "have"}),
        )
        .unwrap();
    let remembered = fixture
        .call("list_remembered_qualifications", json!({}))
        .unwrap();
    fixture.config.db_port = 1;
    fixture.save_config();
    let session = fixture.call("start_evaluation", submit()).unwrap();
    assert!(session["id"].as_str().unwrap().starts_with("session-"));
    assert_eq!(
        session["acceptedReport"]["score"], 0,
        "fallback must not reuse durable qualifications"
    );
    let accepted = fixture
        .call(
            "recalculate_evaluation",
            recalculate(
                &session,
                json!([{"criterionIndex": 0, "verdict": "partially_have"}]),
            ),
        )
        .unwrap();
    assert_eq!(accepted["acceptedReport"]["score"], 50);
    assert_eq!(
        fixture
            .call("list_remembered_qualifications", json!({}))
            .unwrap(),
        json!([])
    );
    assert_eq!(
        fixture.call("list_evaluations", json!({})).unwrap(),
        json!([])
    );
    assert_eq!(
        fixture.call("start_evaluation", submit()).unwrap()["acceptedReport"]["score"],
        0,
        "Session Confirmations must not become reusable qualifications"
    );
    let disk = session_tests::disk(fixture._root.path());
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    assert_eq!(
        session_tests::disk(fixture._root.path()),
        disk,
        "direct drafts and Session data stay off disk"
    );
    fixture.take_events();
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let operation = pending(&fixture.window, "retry_evaluation", retry(&accepted));
    gate.wait();
    fixture.config = connected;
    fixture.save_config();
    // The production readiness command discards Session work while retry is in flight.
    let checks = fixture.call("run_diagnostics", json!({})).unwrap();
    assert!(checks
        .as_array()
        .unwrap()
        .iter()
        .any(|check| check["id"] == "migrations" && check["status"] == "ready"));
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap_err()["code"],
        "not_found"
    );
    let history = fixture.call("list_evaluations", json!({})).unwrap();
    assert_eq!(
        history.as_array().unwrap().len(),
        1,
        "Session work must not migrate on connect"
    );
    assert_eq!(history[0]["id"], durable["id"]);
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": durable["id"]}))
            .unwrap(),
        durable
    );
    assert_eq!(
        fixture
            .call("list_remembered_qualifications", json!({}))
            .unwrap(),
        remembered
    );
    gate.open();
    assert_eq!(operation.join().unwrap().unwrap_err()["code"], "not_found");
    assert!(
        fixture
            .take_events()
            .iter()
            .all(|event| event["type"] != "finished"),
        "a discarded Session cannot announce a retained terminal result"
    );
    assert_eq!(
        fixture.call("generate_documents_direct", direct()).unwrap()["documents"][0]["kind"],
        "cv"
    );
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": durable["id"]}))
            .unwrap(),
        durable
    );
    fixture.config.db_port = 1;
    fixture.save_config();
    assert_eq!(
        fixture
            .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
            .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        fixture
            .call(
                "recalculate_evaluation",
                recalculate(&accepted, json!([{"criterionIndex": 0, "verdict": "have"}]))
            )
            .unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(
        fixture.call("start_evaluation", submit()).unwrap()["lifecycle"],
        "accepted"
    );
}

const ENGLISH_CV: &str = "# Alex Example\n\n## Summary\n\nSystems developer.\n\n## Experience\n\n### Rust Developer - Acme\n\n- Built Rust systems experience into production services.\n- Maintained PostgreSQL schemas.\n";
const GERMAN_CV: &str = "# Alex Beispiel\n\n## Berufserfahrung\n\n### Entwickler - Acme\n\n- Entwicklung von Rust Diensten.\n";
const REQUIREMENTS_POSTING: &str = "Requirements:\nRust systems experience";

/// Save `content` as the only career material, so it is the Primary CV.
fn primary_cv(fixture: &mut Fixture, content: &str) -> std::path::PathBuf {
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, content).unwrap();
    fixture.config.career_material_paths = vec![source.to_string_lossy().into_owned()];
    fixture.save_config();
    source
}

fn with_generator(mut request: Value, generator: &str) -> Value {
    request["request"]["generator"] = json!(generator);
    request
}

fn direct_from(source: &std::path::Path, kinds: Value) -> Value {
    json!({"request": {"posting": REQUIREMENTS_POSTING, "paths": [source], "kinds": kinds}})
}

#[test]
#[ignore = "requires installed OpenCode and JOBFINDER_TEST_MODEL; sends only fictional text"]
fn installed_opencode_reviews_two_passages_with_selected_model() {
    let mut fixture = Fixture::new();
    let model = std::env::var("JOBFINDER_TEST_MODEL").unwrap();
    let cv = primary_cv(&mut fixture, "# Alex Example\n## Profile\nJunior baker.\n## Education\nStudied at Example College and Maple School.\n");
    let catalog = fixture.call("opencode_models", json!({})).unwrap();
    let (id, effort) = model.split_once('#').unwrap();
    assert!(catalog["models"].as_array().unwrap().iter().any(
        |item| item["id"] == id && item["efforts"].as_array().unwrap().contains(&json!(effort))
    ));
    let draft = "Junior baker.\n\nI studied at Example College.";
    let mut request = json!({"model":"example/unlisted#invalid", "request":{
        "original":draft, "draft":draft, "posting":"Example Bakery is hiring a junior baker.", "paths":[cv],
        "comments":[
            {"start":0,"end":13,"quote":"Junior baker.","note":"Write this as 'I am a junior baker.'"},
            {"start":15,"end":draft.len(),"quote":"I studied at Example College.","note":"Also mention my studies at Maple School."}
        ]
    }});
    assert!(fixture
        .call("apply_document_feedback", request.clone())
        .unwrap_err()
        .as_str()
        .unwrap()
        .contains("Refresh OpenCode models"));
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
    request["model"] = json!(model);
    let response = fixture.call("apply_document_feedback", request).unwrap();
    let revised = response["corrected"].as_str().unwrap();
    assert!(revised.contains("I am a junior baker"));
    assert!(revised.contains("Maple School"));
}

#[test]
fn review_learns_from_a_direct_letter_without_postgres_and_can_forget() {
    let mut fixture = Fixture::new();
    let cv = primary_cv(&mut fixture, ENGLISH_CV);
    let generate = || {
        fixture
            .call(
                "generate_documents_direct",
                direct_from(&cv, json!(["cover_letter"])),
            )
            .unwrap()["documents"][0]["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let letter = generate();
    let enclosure = "Enclosure: CV";
    assert!(letter.contains(enclosure));
    let draft = format!(
        "🖊 {}",
        letter.replace("Systems developer.", "I build systems.")
    );
    let start = draft
        .split_once(enclosure)
        .unwrap()
        .0
        .encode_utf16()
        .count();
    let mut request = json!({"request":{
        "original":letter, "draft":draft, "posting":REQUIREMENTS_POSTING, "paths":[cv],
        "comments":[{"start":start,"end":start+enclosure.len(),"quote":enclosure,"note":"remove this"}]
    }});
    let reply = json!({
        "edits":[{"before":enclosure,"after":""}], "summary":"Removed the enclosure.",
        "preferences":[{"rule":"omit_enclosure","language":"both"}],
        "suggestions":["Polish the closing."], "defects":["fragments"]
    });
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", format!("review:{reply}"));
    let result = fixture
        .call("apply_document_feedback", request.clone())
        .unwrap();
    assert_eq!(result["corrected"], draft.replace(enclosure, ""));
    assert_eq!(
        fixture
            .call("feedback_status", json!({"id":result["id"]}))
            .unwrap(),
        result["status"]
    );
    assert!(!generate().contains(enclosure));
    let history = fixture.call("feedback_history", json!({})).unwrap();
    assert_eq!(history["reviews"][0]["id"], result["id"]);
    assert_eq!(
        history["reviews"][0]["feedback"][0],
        "“Enclosure: CV” — remove this"
    );
    assert_eq!(history["preferences"][0]["reviewId"], result["id"]);
    let mut preference = history["preferences"][0].clone();
    preference["newLanguage"] = json!("german");
    let changed = fixture
        .call("update_writing_preference", preference.clone())
        .unwrap();
    assert_eq!(generate(), letter);
    assert!(fixture
        .call("update_writing_preference", preference)
        .is_err());
    let mut forget = changed["preferences"][0].clone();
    forget["newLanguage"] = Value::Null;
    let forgotten = fixture.call("update_writing_preference", forget).unwrap();
    assert_eq!(forgotten["preferences"], json!([]));
    assert_eq!(forgotten["reviews"], history["reviews"]);
    request["request"]["comments"][0]["start"] = json!(start - 1);
    assert!(fixture.call("apply_document_feedback", request).is_err());
    assert_eq!(std::fs::read_to_string(cv).unwrap(), ENGLISH_CV);
}

#[test]
fn german_review_scopes_learning_and_keeps_private_feedback_out_of_future_prompts() {
    let mut fixture = Fixture::new();
    let cv = primary_cv(&mut fixture, GERMAN_CV);
    fixture.config.german_primary_cv_path = Some(cv.to_string_lossy().into_owned());
    fixture.config.career_material_paths.clear();
    fixture.save_config();
    let mut request = direct_from(&cv, json!(["cover_letter"]));
    request["request"]["documentLanguage"] = json!("german");
    let generate = || {
        fixture
            .call("generate_documents_direct", request.clone())
            .unwrap()
    };
    let first = generate();
    let original = first["documents"][0]["content"].as_str().unwrap();
    assert!(original.contains("Anlagen"));
    let reply = json!({
        "edits":[],"summary":"Private review summary","suggestions":[],"defects":[],
        "preferences":[{"rule":"omit_enclosure","language":"german"}]
    });
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", format!("review:{reply}"));
    fixture
        .call(
            "apply_document_feedback",
            json!({"request":{
                "original":original, "draft":original.replace("Anlagen", ""), "comments":[],
                "posting":REQUIREMENTS_POSTING, "paths":[cv]
            }}),
        )
        .unwrap();
    let next = generate();
    assert!(!next["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Anlagen"));
    assert_eq!(
        next["explanation"]["coverLetter"]["appliedRules"],
        json!(["omit_enclosure"])
    );
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "documents_echo");
    for kind in ["cover_letter", "cv"] {
        let output = fixture
            .call(
                "generate_documents_direct",
                with_generator(direct_from(&cv, json!([kind])), "opencode"),
            )
            .unwrap();
        let echo: Value =
            serde_json::from_str(output["documents"][0]["content"].as_str().unwrap()).unwrap();
        let prompt = echo["prompt"].as_str().unwrap();
        assert_eq!(
            prompt.contains("german: omit enclosure"),
            kind == "cover_letter"
        );
        assert!(!prompt.contains("Private review summary"));
    }
}

#[test]
fn a_missing_development_checkout_keeps_the_correction_and_personal_learning() {
    let fixture = Fixture::new();
    let directory = &fixture.app.state::<Store>().directory;
    let missing = fixture._root.path().join("moved-checkout");
    let previous = json!({"checkout":missing,"preferences":[],"reviews":[]});
    std::fs::write(
        directory.join("document-reviews.json"),
        previous.to_string(),
    )
    .unwrap();
    let reply = json!({
        "edits":[{"before":"I utilizing","after":"I utilize"}],
        "summary":"Fixed the verb form.","suggestions":[],"defects":["verb_form"],
        "preferences":[{"rule":"omit_enclosure","language":"both"}]
    });
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", format!("review:{reply}"));
    let result = fixture.call("apply_document_feedback",json!({"request":{
        "original":"I utilizing Rust.\nEnclosure: CV","draft":"I utilizing Rust.",
        "posting":REQUIREMENTS_POSTING,"comments":[{"start":0,"end":11,"quote":"I utilizing","note":"Fix the grammar"}]
    }})).unwrap();
    assert_eq!(result["corrected"], "I utilize Rust.");
    assert!(result["status"]
        .as_str()
        .unwrap()
        .starts_with("Unresolved:"));
    let history = fixture.call("feedback_history", json!({})).unwrap();
    assert_eq!(history["preferences"][0]["reviewId"], result["id"]);
    assert_eq!(history["reviews"][0]["status"], result["status"]);
    assert!(!missing.exists());
}

#[test]
fn invalid_review_changes_nothing_and_a_vault_is_never_a_checkout() {
    let fixture = Fixture::new();
    let history = || fixture.call("feedback_history", json!({})).unwrap();
    let before = history();
    assert!(fixture
        .call(
            "configure_development_harness",
            json!({"checkout":fixture.config.repository})
        )
        .is_err());
    let request = json!({"request":{"posting":REQUIREMENTS_POSTING,"original":"Hello","draft":"Dear team, hello hello", "comments":[]}});
    for (edits, defects) in [
        (json!([{"before":"hello","after":"goodbye"}]), json!([])),
        (
            json!([{"before":"Dear team","after":"Hello"},{"before":"team","after":"all"}]),
            json!([]),
        ),
        (
            json!([]),
            json!(["Put applicant details in generator source"]),
        ),
    ] {
        let reply = json!({"edits":edits,"defects":defects,"summary":"Review","suggestions":[],"preferences":[{"rule":"omit_profile","language":"both"}]});
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", format!("review:{reply}"));
        assert!(fixture
            .call("apply_document_feedback", request.clone())
            .is_err());
        assert_eq!(history(), before);
    }
}

#[test]
fn direct_prepared_paragraphs_read_current_text_and_warn_on_missing_file() {
    let mut fixture = Fixture::new();
    let cv = primary_cv(&mut fixture, ENGLISH_CV);
    let path = cv.with_file_name("paragraphs.md");
    fixture.config.prepared_paragraphs_path = Some(path.to_string_lossy().into_owned());
    fixture.save_config();
    let generate = || {
        fixture
            .call(
                "generate_documents_direct",
                direct_from(&cv, json!(["cover_letter"])),
            )
            .unwrap()
    };
    let missing = generate();
    assert!(missing["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Systems developer."));
    assert!(missing["explanation"]["coverLetter"]["warnings"][0]
        .as_str()
        .unwrap()
        .contains("could not be read"));
    std::fs::write(
        &path,
        "## Availability\nlang: en | slot: closing\n\nAvailable in May.",
    )
    .unwrap();
    let current = generate();
    assert!(current["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Available in May."));
    assert_eq!(
        current["explanation"]["coverLetter"]["preparedParagraphs"][0]["title"],
        "Availability"
    );
    assert!(current["explanation"]["coverLetter"]["warnings"].is_null());
}

#[test]
fn postgres_letter_review_preserves_generation_and_edits_until_save() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let cv = primary_cv(&mut fixture, ENGLISH_CV);
    let mut start = submit();
    start["paths"] = json!([cv]);
    let evaluation = fixture.call("start_evaluation", start).unwrap();
    let generate = |replace| {
        fixture.call("generate_documents", json!({"request":{
            "evaluationId":evaluation["id"], "kinds":["cover_letter"],"replaceExisting":replace,"generator":"algorithm"
        }})).unwrap()[0].clone()
    };
    let letter = generate(false);
    let original = letter["content"].as_str().unwrap();
    let draft = original.replace("Enclosure: CV", "");
    assert_ne!(original, draft);
    let reply = json!({
        "edits":[],"summary":"Omitted the enclosure.",
        "preferences":[{"rule":"omit_enclosure","language":"both"}],
        "suggestions":[], "defects":[]
    });
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", format!("review:{reply}"));
    let review = fixture
        .call(
            "apply_document_feedback",
            json!({"request":{
                "original":original, "draft":draft, "comments":[], "posting":evaluation["posting"],
                "evaluationId":evaluation["id"],"documentId":letter["id"]
            }}),
        )
        .unwrap();
    assert_eq!(review["corrected"], draft);
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id":evaluation["id"]}))
        .unwrap();
    assert_eq!(loaded["documents"][0], letter);
    let saved = fixture
        .call(
            "save_generated_document",
            json!({
                "evaluationId":evaluation["id"], "documentId":letter["id"], "content":draft
            }),
        )
        .unwrap();
    assert_eq!(saved["content"], draft);
    assert_eq!(saved["generatedContent"], original);
    assert_eq!(saved["generationRunId"], letter["generationRunId"]);
    assert!(!generate(true)["content"]
        .as_str()
        .unwrap()
        .contains("Enclosure: CV"));
}

#[test]
fn postgres_prepared_paragraphs_generation_and_replace_keep_frozen_text() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let cv = primary_cv(&mut fixture, ENGLISH_CV);
    let path = cv.with_file_name("paragraphs.md");
    let mut start = submit();
    start["paths"] = json!([cv]);
    let old = fixture.call("start_evaluation", start.clone()).unwrap();
    let markdown = "## Availability\nlang: en | slot: closing\n\nAvailable in May.";
    std::fs::write(&path, markdown).unwrap();
    fixture.config.prepared_paragraphs_path = Some(path.to_string_lossy().into_owned());
    fixture.save_config();
    let evaluation = fixture.call("start_evaluation", start).unwrap();
    assert!(evaluation["preparedParagraphs"].is_null());
    assert_eq!(evaluation["snapshots"].as_array().unwrap().len(), 1);
    let generate = |id: &Value, replace| {
        fixture.call("generate_documents", json!({"request": {
            "evaluationId": id, "kinds": ["cover_letter"], "replaceExisting": replace, "documentLanguage": "english"
        }})).unwrap()[0]["content"].as_str().unwrap().to_owned()
    };
    std::fs::write(&path, markdown.replace("May", "July")).unwrap();
    let legacy = generate(&old["id"], false);
    assert!(!legacy.contains("Available in July."));
    assert!(legacy.contains("Systems developer."));
    assert!(generate(&evaluation["id"], false).contains("Available in May."));
    std::fs::remove_file(&path).unwrap();
    assert!(generate(&evaluation["id"], true).contains("Available in May."));
}

#[test]
fn direct_german_documents_use_current_primary_cv_and_preserve_job_dates() {
    let mut fixture = Fixture::new();
    let english = primary_cv(&mut fixture, ENGLISH_CV);
    let german = english.with_file_name("lebenslauf.md");
    let paragraphs = english.with_file_name("paragraphs.md");
    std::fs::write(
        &paragraphs,
        "## English\nlang: en | slot: closing\n\nAvailable in June.\n\n\
         ## Deutsch\nlang: de | slot: closing\n\nIch kann  im Juni anfangen.",
    )
    .unwrap();
    let cv = include_str!("fixtures/examples/cv-de.md");
    std::fs::write(&german, cv).unwrap();
    let mut config = serde_json::to_value(&fixture.config).unwrap();
    config["englishPrimaryCvPath"] = json!(english);
    config["germanPrimaryCvPath"] = json!(german);
    config["preparedParagraphsPath"] = json!(paragraphs);
    config["careerMaterialPaths"] = json!([]);
    assert_eq!(
        fixture
            .call("save_config", json!({"config": config}))
            .unwrap()["status"],
        "ready"
    );
    let posting = include_str!("fixtures/examples/clean-de/posting.txt");
    // The built-in generator ignores `paths`: it reads the Primary CV set in
    // Settings for the Document Language, here the German one, even though
    // only the English file is passed.
    let mut request = json!({"request": {"posting": posting, "paths": [english], "kinds": ["cv"]}});
    let generated = fixture
        .call("generate_documents_direct", request.clone())
        .unwrap();
    let content = generated["documents"][0]["content"].as_str().unwrap();
    assert!(content
        .contains("### Werkstudentin Softwareentwicklung – Lattice Orchard\n03/2025 – heute"));
    assert!(
        content.contains("### Praktikantin Softwareentwicklung – Harbour Kite\n08/2024 – 02/2025")
    );
    assert!(
        !content.contains("Alex Example"),
        "the English file in `paths` must not supply German wording"
    );

    std::fs::write(&german, cv.replace("Nora Linden", "Nora Updated")).unwrap();
    let generated = fixture
        .call("generate_documents_direct", request.clone())
        .unwrap();
    assert!(generated["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Nora Updated"));

    request["request"]["kinds"] = json!(["cv", "cover_letter"]);
    request["request"]["company"] = json!({"name": "Acme", "role": "Softwareentwicklerin"});
    let generated = fixture
        .call("generate_documents_direct", request.clone())
        .unwrap();
    let letter = generated["documents"][1]["content"].as_str().unwrap();
    assert!(letter.starts_with("Nora Updated\n\n"));
    assert!(letter
        .contains("**Bewerbung als Softwareentwicklerin**\n\nSehr geehrte Damen und Herren,\n\n"));
    assert_eq!(letter.lines().last(), Some("Anlagen"));
    assert!(letter.contains("\n\nIch kann  im Juni anfangen.\n\n"));
    assert!(!letter.contains("Available in June."));
    assert_eq!(
        generated["explanation"]["coverLetter"]["preparedParagraphs"][0]["title"],
        "Deutsch"
    );
    let excerpt = "Kieselwerk Energie entwickelt Software für kommunale Energieteams.";
    assert!(!letter.contains(excerpt));
    request["request"]["kinds"] = json!(["cover_letter"]);
    let generate_letter = |request: Value| {
        fixture.call("generate_documents_direct", request).unwrap()["documents"][0]["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    request["request"]["company"]
        .as_object_mut()
        .unwrap()
        .remove("name");
    request["request"]["company"]["focus"] = json!(excerpt);
    request["request"]["company"]["source"] = json!("posting_german_excerpt");
    assert!(generate_letter(request.clone())
        .contains(&format!("In Ihrer Stellenanzeige heißt es: „{excerpt}“")));
    request["request"]["company"]["focus"] = json!("Wir entwickeln Software für die Logistik.");
    assert!(!generate_letter(request.clone()).contains("für die Logistik"));
    request["request"]["company"] = json!({
        "name": "Acme", "focus": "entwickelt Software für kommunale Energieteams", "source": "user"
    });
    assert!(generate_letter(request.clone())
        .contains("Acme entwickelt Software für kommunale Energieteams."));
    request["request"]["kinds"] = json!(["cv"]);
    request["request"]["documentLanguage"] = json!("english");
    let generated = fixture.call("generate_documents_direct", request).unwrap();
    assert!(generated["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Alex Example"));
}

#[test]
fn language_options_detect_posting_text_and_gate_only_confident_cv_mismatches() {
    let mut fixture = Fixture::new();
    let de = std::path::Path::new(&fixture.config.repository).join("german.md");
    std::fs::write(&de, "# Nora Linden\n- Rust, TypeScript\n").unwrap();
    fixture.config.german_primary_cv_path = Some(de.to_string_lossy().into_owned());
    fixture.save_config();
    let options = |posting: &str| {
        fixture
            .call("document_language_options", json!({"posting": posting}))
            .unwrap()
    };
    let short = options("Rust in in an an (m/w/d)");
    assert_eq!(short["detected"], Value::Null);
    assert_eq!(short["selected"], "german");
    assert_eq!(
        short["german"],
        Value::Null,
        "Unknown CV language passes when explicit"
    );
    assert_eq!(short["english"], "No English Primary CV is set. Add one in Settings, or choose German. jobFinder does not translate documents.");
    let mixed = options("Developer (m/w/d)\nDetails für das Team\nYou will work with the team and use our tools for this role.");
    assert_eq!(mixed["detected"], "english");
    assert_eq!(
        mixed["selected"], "english",
        "Do not swap a confident detection"
    );
    assert_eq!(options("für über während und mit")["detected"], "german");
    assert_eq!(
        options("the and with for of der und mit")["detected"],
        Value::Null
    );

    std::fs::write(&de, ENGLISH_CV).unwrap();
    let mismatch = options("Rust");
    assert_eq!(mismatch["german"], "The German Primary CV looks English. Check the file chosen in Settings. jobFinder does not translate documents.");
    assert_eq!(mismatch["english"], "No English Primary CV is set. Add one in Settings. jobFinder does not translate documents.");
}

#[test]
fn postgres_german_generation_and_replace_use_only_the_matching_frozen_cv() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let repository = std::path::Path::new(&fixture.config.repository);
    let en = repository.join("english.md");
    let de = repository.join("german.md");
    let other = repository.join("portfolio.md");
    let paragraphs = repository.join("paragraphs.md");
    let frozen_availability = "Ich kann im Juni anfangen.";
    std::fs::write(
        &paragraphs,
        format!("## Verfügbarkeit\nlang: de | slot: closing\n\n{frozen_availability}"),
    )
    .unwrap();
    let cv = include_str!("fixtures/examples/cv-de.md");
    std::fs::write(&en, ENGLISH_CV).unwrap();
    std::fs::write(&de, cv).unwrap();
    std::fs::write(&other, "Supplementary evidence").unwrap();
    fixture.config.english_primary_cv_path = Some(en.to_string_lossy().into_owned());
    fixture.config.german_primary_cv_path = Some(de.to_string_lossy().into_owned());
    fixture.config.prepared_paragraphs_path = Some(paragraphs.to_string_lossy().into_owned());
    fixture.save_config();

    let mut start = submit();
    start["paths"] = json!([other, de, en]);
    let excerpt = "Wir entwickeln Software für Unternehmen.";
    start["posting"] = json!(format!(
        "Requirements:\nRust systems experience\n\nÜber uns:\n{excerpt}"
    ));
    let evaluation = fixture.call("start_evaluation", start).unwrap();
    assert_eq!(evaluation["lifecycle"], "accepted");
    let frozen_paths: Vec<_> = evaluation["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|snapshot| snapshot["sourcePath"].clone())
        .collect();
    assert_eq!(frozen_paths, vec![json!(en), json!(de), json!(other)]);
    let mut request = json!({"request": {
        "evaluationId": evaluation["id"], "kinds": ["cv"], "replaceExisting": false, "documentLanguage": "german"
    }});
    let generate_content = |fixture: &Fixture, request| {
        fixture.call("generate_documents", request).unwrap()[0]["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(generate_content(&fixture, request.clone()).contains("Nora Linden"));
    std::fs::write(&de, cv.replace("Nora Linden", "Unfrozen edit")).unwrap();
    std::fs::write(
        &paragraphs,
        "## Verfügbarkeit\nlang: de | slot: closing\n\nIch kann im August anfangen.",
    )
    .unwrap();
    let mut letter_request = request.clone();
    letter_request["request"]["kinds"] = json!(["cover_letter"]);
    let letter = generate_content(&fixture, letter_request.clone());
    assert!(letter.starts_with("Nora Linden\n\n"));
    assert!(letter.contains("Sehr geehrte Damen und Herren,"));
    assert!(!letter.contains("Unfrozen edit"));
    assert!(letter.contains(frozen_availability));
    assert!(!letter.contains("im August"));
    assert!(!letter.contains(excerpt));
    letter_request["request"]["replaceExisting"] = json!(true);
    assert_eq!(generate_content(&fixture, letter_request.clone()), letter);
    letter_request["request"]["company"] = json!({
        "focus": excerpt, "source": "posting_german_excerpt"
    });
    let replaced = generate_content(&fixture, letter_request);
    assert!(replaced.contains(&format!("In Ihrer Stellenanzeige heißt es: „{excerpt}“")));
    assert!(replaced.contains(frozen_availability));
    request["request"]["replaceExisting"] = json!(true);
    assert!(generate_content(&fixture, request.clone()).contains("Nora Linden"));
    std::fs::remove_file(&de).unwrap();
    assert!(generate_content(&fixture, request.clone()).contains("Nora Linden"));
    let options = fixture
        .call(
            "document_language_options",
            json!({"posting": "Ignored", "evaluationId": evaluation["id"]}),
        )
        .unwrap();
    assert_eq!(options["german"], Value::Null);

    let updated = de.with_file_name("new-german.md");
    std::fs::write(&updated, cv).unwrap();
    fixture.config.german_primary_cv_path = Some(updated.to_string_lossy().into_owned());
    fixture.save_config();
    let error = fixture.call("generate_documents", request).unwrap_err();
    assert_eq!(error["code"], "primary_cv_not_in_evaluation");
    assert_eq!(error["message"], "This Evaluation was started without the German Primary CV now set in Settings. Start a new Evaluation to use it, or choose English.");
    let options = fixture
        .call(
            "document_language_options",
            json!({"posting": "Ignored", "evaluationId": evaluation["id"]}),
        )
        .unwrap();
    assert_eq!(options["german"], error["message"]);
    let loaded = fixture
        .call(
            "load_evaluation",
            json!({"evaluation_id": evaluation["id"]}),
        )
        .unwrap();
    assert!(loaded["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Nora Linden"));
}

#[test]
fn direct_short_form_changes_only_the_cv() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    let mut request = direct_from(&source, json!(["cv", "cover_letter"]));
    let full = fixture
        .call("generate_documents_direct", request.clone())
        .unwrap();
    request["request"]["shortForm"] = json!(true);
    let short = fixture.call("generate_documents_direct", request).unwrap();
    assert!(full["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Maintained PostgreSQL schemas."));
    assert!(!short["documents"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Maintained PostgreSQL schemas."));
    assert_eq!(full["documents"][1], short["documents"][1]);
    assert_eq!(full["explanation"]["cv"], short["explanation"]["cv"]);
}

#[test]
fn algorithm_generates_direct_documents_without_opencode() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let request = with_generator(
        direct_from(&source, json!(["cv", "cover_letter"])),
        "algorithm",
    );
    let generated = fixture.call("generate_documents_direct", request).unwrap();
    let documents = generated["documents"].as_array().unwrap();
    assert_eq!(documents.len(), 2);
    // The same explanation the generation Run records.
    let explanation = &generated["explanation"];
    assert_eq!(explanation["version"], 1);
    assert_eq!(explanation["generator"], "algorithm");
    assert_eq!(explanation["company"], Value::Null);
    assert_eq!(explanation["truncated"], false);
    let line = json!({"text": "Built Rust systems experience into production services.",
        "job": "Rust Developer - Acme", "matched": "requirement",
        "requirement": "Rust systems experience"});
    assert_eq!(
        explanation["coverLetter"],
        json!({"form": "neutral", "lines": [line], "dropped": 0, "technologies": ["Rust"]})
    );
    let requirement = &explanation["cv"]["requirements"][0];
    assert_eq!(requirement["title"], "Rust systems experience");
    assert_eq!(
        requirement["evidence"],
        json!([{"job": "Rust Developer - Acme",
            "text": "Built Rust systems experience into production services."}])
    );
    let content = |kind: &str| {
        documents
            .iter()
            .find(|document| document["kind"] == kind)
            .unwrap()["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(content("cv").contains("- Built Rust systems experience into production services."));
    let letter = content("cover_letter");
    let today = chrono::Local::now().format("%-d %B %Y").to_string();
    assert!(letter.starts_with(&format!("Alex Example\n\n{today}\n\n")));
    assert!(letter.contains("\n\nDear Hiring Manager,\n\n"));
    assert!(
        std::fs::read_dir(&fixture.config.working_directory)
            .unwrap()
            .next()
            .is_none(),
        "the built-in generator materializes nothing"
    );
    assert!(
        fixture.app.state::<ActiveOperations>().begin().is_ok(),
        "generation must release the active slot"
    );
    assert_eq!(
        fixture
            .call(
                "generate_documents_direct",
                with_generator(direct_from(&source, json!(["cv"])), "opencode")
            )
            .unwrap_err()["code"],
        "opencode_unavailable"
    );
}

#[test]
fn algorithm_failures_and_unknown_generators_use_fixed_errors() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, GERMAN_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let error = fixture
        .call(
            "generate_documents_direct",
            with_generator(direct_from(&source, json!(["cover_letter"])), "algorithm"),
        )
        .unwrap_err();
    assert_eq!(error["code"], "primary_cv_not_english");
    assert_eq!(error["message"], "The Primary CV does not look English. Add an English Primary CV in Settings. jobFinder does not translate documents.");
    for generator in ["gpt", "Algorithm", ""] {
        for (command, request) in [
            (
                "generate_documents_direct",
                direct_from(&source, json!(["cv"])),
            ),
            ("generate_documents", generate(&json!({"id": "1"}), false)),
        ] {
            assert_eq!(
                fixture
                    .call(command, with_generator(request, generator))
                    .unwrap_err()["code"],
                "invalid",
                "{command} accepted generator {generator:?}"
            );
        }
    }
}

#[test]
fn algorithm_cancellation_before_acceptance_wins() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(
        &fixture.window,
        "generate_documents_direct",
        with_generator(direct_from(&source, json!(["cv"])), "algorithm"),
    );
    gate.wait();
    fixture.call("cancel_active_evaluation", json!({})).unwrap();
    gate.open();
    assert_eq!(generation.join().unwrap().unwrap_err()["code"], "cancelled");
    assert_eq!(
        fixture
            .call(
                "generate_documents_direct",
                with_generator(direct_from(&source, json!(["cv"])), "algorithm")
            )
            .unwrap()["documents"][0]["kind"],
        "cv",
        "cancellation releases the active slot"
    );
}

#[test]
fn postgres_algorithm_generation_records_local_provenance() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let evaluate = |fixture: &Fixture| {
        let accepted = fixture
            .call(
                "start_evaluation",
                json!({"posting": REQUIREMENTS_POSTING, "paths": [source],
                    "timeout_ms": null, "on_event": "__CHANNEL__:1"}),
            )
            .unwrap();
        fixture.take_events();
        assert_eq!(accepted["lifecycle"], "accepted");
        accepted
    };
    let accepted = evaluate(&fixture);
    let mut request = with_generator(generate(&accepted, false), "algorithm");
    request["request"]["kinds"] = json!(["cv", "cover_letter"]);
    let documents = fixture.call("generate_documents", request).unwrap();
    assert_eq!(documents.as_array().unwrap().len(), 2);
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let run = loaded["runs"].as_array().unwrap().last().unwrap();
    assert_eq!(run["purpose"], "document_generation");
    assert_eq!(run["lifecycle"], "completed");
    assert_eq!(run["priorRunId"], accepted["reportRunId"]);
    for (field, expected) in [
        ("provider", "local"),
        ("endpoint", "local"),
        ("model", "jobfinder.algorithm"),
        ("effort", "deterministic"),
        ("promptVersion", "documents.algorithm.v7"),
        ("contractVersion", "jobfinder.run.v1"),
    ] {
        assert_eq!(run[field], expected, "{field}");
    }
    let prompt: Value = serde_json::from_str(run["prompt"].as_str().unwrap()).unwrap();
    assert_eq!(prompt["version"], documents::PROMPT_VERSION);
    assert_eq!(prompt["origin"], "evaluation");
    assert_eq!(prompt["shortForm"], false);
    for document in documents.as_array().unwrap() {
        assert_eq!(document["generationRunId"], run["id"]);
        assert!(loaded["documents"].as_array().unwrap().contains(document));
    }
    assert_eq!(loaded["documents"].as_array().unwrap().len(), 2);
    // The Run records what went into the documents as its only diagnostic.
    assert_eq!(run["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(run["diagnostics"][0]["kind"], "document_explanation");
    let bytes =
        serde_json::from_value::<Vec<u8>>(run["diagnostics"][0]["content"].clone()).unwrap();
    let explanation: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(explanation["generator"], "algorithm");
    assert_eq!(explanation["coverLetter"]["form"], "neutral");
    assert_eq!(
        explanation["cv"]["requirements"][0]["title"],
        "Rust systems experience"
    );
    assert_eq!(explanation["truncated"], false);

    let mut replacement = with_generator(generate(&accepted, true), "algorithm");
    replacement["request"]["kinds"] = json!(["cv"]);
    replacement["request"]["shortForm"] = json!(true);
    let replaced = fixture.call("generate_documents", replacement).unwrap();
    let cv = replaced
        .as_array()
        .unwrap()
        .iter()
        .find(|doc| doc["kind"] == "cv")
        .unwrap();
    assert!(!cv["content"]
        .as_str()
        .unwrap()
        .contains("Maintained PostgreSQL schemas."));
    let reloaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let replaced_run = reloaded["runs"].as_array().unwrap().last().unwrap();
    let prompt: Value = serde_json::from_str(replaced_run["prompt"].as_str().unwrap()).unwrap();
    assert_eq!(prompt["shortForm"], true);
    assert_eq!(cv["generationRunId"], replaced_run["id"]);

    // A non-English Primary CV is a failed Run with only the fixed outcome.
    primary_cv(&mut fixture, GERMAN_CV);
    let german = evaluate(&fixture);
    let error = fixture
        .call(
            "generate_documents",
            with_generator(generate(&german, false), "algorithm"),
        )
        .unwrap_err();
    assert_eq!(error["code"], "primary_cv_not_english");
    let reloaded = fixture
        .call("load_evaluation", json!({"evaluation_id": german["id"]}))
        .unwrap();
    assert!(reloaded["documents"].as_array().unwrap().is_empty());
    let runs = reloaded["runs"].as_array().unwrap();
    assert_eq!(runs.len(), german["runs"].as_array().unwrap().len() + 1);
    let failed = runs.last().unwrap();
    assert_eq!(failed["purpose"], "document_generation");
    assert_eq!(failed["lifecycle"], "failed");
    assert_eq!(failed["provider"], "local");
    assert_eq!(failed["promptVersion"], documents::PROMPT_VERSION);
    let prompt: Value = serde_json::from_str(failed["prompt"].as_str().unwrap()).unwrap();
    // Company details are recorded too; this request carried none.
    assert_eq!(
        prompt,
        json!({"version": documents::PROMPT_VERSION, "origin": "evaluation", "kinds": ["cv"], "shortForm": false,
            "documentLanguage": "english", "requestedLanguage": null, "postingLanguage": null,
            "company": null, "role": null, "focus": null, "source": null, "sourceUrl": null})
    );
    assert_eq!(failed["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(failed["diagnostics"][0]["kind"], "generation_outcome");
    let bytes =
        serde_json::from_value::<Vec<u8>>(failed["diagnostics"][0]["content"].clone()).unwrap();
    let outcome: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(outcome["outcome"], "primary_cv_not_english");
    assert_eq!(outcome["code"], "primary_cv_not_english");
}

fn with_company(mut request: Value, company: Value) -> Value {
    request["request"]["company"] = company;
    request
}

#[test]
fn confirmed_company_details_reach_the_built_in_letter_or_are_rejected() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let letter = |request: Value| {
        fixture.call("generate_documents_direct", request).unwrap()["documents"][0]["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let neutral = letter(direct_from(&source, json!(["cover_letter"])));
    let confirmed = letter(with_company(
        direct_from(&source, json!(["cover_letter"])),
        json!({"name": " Contoso ", "role": "Data Engineer",
            "focus": "builds analytics for retailers.", "source": "user"}),
    ));
    // The posting and the CV both name Rust.
    assert!(confirmed.contains(
        "\n\nI am applying for the Data Engineer position at Contoso. Contoso builds analytics for retailers. \
         Your focus on Rust matches my experience.\n\n"
    ));
    assert!(!neutral.contains("Contoso"));
    // The explanation lists the normalised company details the letter used.
    let explained = fixture
        .call(
            "generate_documents_direct",
            with_company(
                direct_from(&source, json!(["cover_letter"])),
                json!({"name": " Contoso ", "role": "Data Engineer",
                    "focus": "builds analytics for retailers.", "source": "user"}),
            ),
        )
        .unwrap()["explanation"]
        .clone();
    assert_eq!(
        explained["company"],
        json!({"name": "Contoso", "role": "Data Engineer",
            "focus": "builds analytics for retailers", "source": "user", "sourceUrl": null})
    );
    // No CV line shares two words with the phrase.
    assert_eq!(explained["coverLetter"]["form"], "company");
    assert_eq!(explained["cv"], Value::Null);
    // Empty company details are the same as none.
    assert_eq!(
        letter(with_company(
            direct_from(&source, json!(["cover_letter"])),
            json!({"name": "", "role": "  "})
        )),
        neutral
    );
    // Unknown fields fail argument deserialization before the command runs.
    assert!(fixture
        .call(
            "generate_documents_direct",
            with_company(
                direct_from(&source, json!(["cover_letter"])),
                json!({"name": "Contoso", "industry": "retail"})
            )
        )
        .is_err());
    for company in [
        json!({"name": "Contoso\nInc"}),
        json!({"name": "Contoso", "focus": "We build tools"}),
        json!({"role": "Data Engineer", "focus": "builds analytics"}),
        json!({"name": "Contoso", "source": "user", "sourceUrl": "https://contoso.example"}),
    ] {
        for (command, request) in [
            (
                "generate_documents_direct",
                direct_from(&source, json!(["cover_letter"])),
            ),
            ("generate_documents", generate(&json!({"id": "1"}), false)),
        ] {
            let error = fixture
                .call(
                    command,
                    with_company(with_generator(request, "algorithm"), company.clone()),
                )
                .unwrap_err();
            assert_eq!(error["code"], "invalid", "{command} accepted {company}");
        }
    }
}

#[test]
fn postgres_confirmed_company_details_are_recorded_in_the_generation_run_only() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let accepted = fixture
        .call(
            "start_evaluation",
            json!({"posting": REQUIREMENTS_POSTING, "paths": [source],
                "timeout_ms": null, "on_event": "__CHANNEL__:1"}),
        )
        .unwrap();
    fixture.take_events();
    let mut request = generate(&accepted, false);
    request["request"]["kinds"] = json!(["cover_letter"]);
    let request = with_company(
        with_generator(request, "algorithm"),
        json!({"name": "Contoso", "role": "Data Engineer",
            "focus": "builds analytics for retailers", "source": "website",
            "sourceUrl": "https://contoso.example/about"}),
    );
    let documents = fixture.call("generate_documents", request).unwrap();
    let letter = documents[0]["content"].as_str().unwrap();
    assert!(letter.contains("I am applying for the Data Engineer position at Contoso."));
    assert!(letter.contains("Contoso builds analytics for retailers"));
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let run = loaded["runs"].as_array().unwrap().last().unwrap();
    assert_eq!(documents[0]["generationRunId"], run["id"]);
    let prompt: Value = serde_json::from_str(run["prompt"].as_str().unwrap()).unwrap();
    for (key, expected) in [
        ("company", "Contoso"),
        ("role", "Data Engineer"),
        ("focus", "builds analytics for retailers"),
        ("source", "website"),
        ("sourceUrl", "https://contoso.example/about"),
    ] {
        assert_eq!(prompt[key], expected, "{key}");
    }
    // The Run's explanation lists the company details with their source.
    let explanation = run["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["kind"] == "document_explanation")
        .unwrap();
    let bytes = serde_json::from_value::<Vec<u8>>(explanation["content"].clone()).unwrap();
    let explanation: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        explanation["company"],
        json!({"name": "Contoso", "role": "Data Engineer",
            "focus": "builds analytics for retailers", "source": "website",
            "sourceUrl": "https://contoso.example/about"})
    );
    // Besides the Run and the letter written from it, nothing keeps the phrase:
    // not the Evaluation's own fields, not the configuration.
    let evaluation = loaded.as_object().unwrap().clone();
    let without_runs = evaluation
        .iter()
        .filter(|(key, _)| *key != "runs" && *key != "documents")
        .map(|(_, value)| value.to_string())
        .collect::<String>();
    assert!(!without_runs.contains("builds analytics for retailers"));
    assert!(!fixture
        .call("load_config", json!({}))
        .unwrap()
        .to_string()
        .contains("Contoso"));
}

#[test]
fn requests_without_a_generator_use_the_configured_default() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let absent = || direct_from(&source, json!(["cv"]));
    let generated = |result: Result<Value, Value>| {
        result.unwrap()["documents"][0]["content"]
            .as_str()
            .unwrap()
            .contains("- Built Rust systems experience into production services.")
    };
    fixture.config.document_generator = "algorithm".into();
    fixture.save_config();
    assert!(generated(
        fixture.call("generate_documents_direct", absent())
    ));
    assert_eq!(
        fixture
            .call(
                "generate_documents_direct",
                with_generator(absent(), "opencode")
            )
            .unwrap_err()["code"],
        "opencode_unavailable",
        "an explicit request overrides the configured default"
    );
    fixture.config.document_generator = "opencode".into();
    fixture.save_config();
    assert_eq!(
        fixture
            .call("generate_documents_direct", absent())
            .unwrap_err()["code"],
        "opencode_unavailable"
    );
    assert!(generated(fixture.call(
        "generate_documents_direct",
        with_generator(absent(), "algorithm")
    )));
}

#[test]
fn the_built_in_generator_is_the_default_without_opencode() {
    let mut fixture = Fixture::new();
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    // A configuration saved before the setting existed carries no field.
    let saved = fixture.call("load_config", json!({})).unwrap();
    assert!(saved["config"].get("documentGenerator").is_none());
    let documents = fixture
        .call(
            "generate_documents_direct",
            direct_from(&source, json!(["cv", "cover_letter"])),
        )
        .unwrap()["documents"]
        .clone();
    assert_eq!(documents.as_array().unwrap().len(), 2);
    assert!(documents[0]["content"]
        .as_str()
        .unwrap()
        .contains("- Built Rust systems experience into production services."));
    assert!(documents[1]["content"]
        .as_str()
        .unwrap()
        .contains("\n\nDear Hiring Manager,\n\n"));
}

#[test]
fn postgres_the_built_in_generator_is_the_saved_default_without_opencode() {
    let mut fixture = Fixture::new();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        return;
    };
    let source = primary_cv(&mut fixture, ENGLISH_CV);
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "missing");
    let accepted = fixture
        .call(
            "start_evaluation",
            json!({"posting": REQUIREMENTS_POSTING, "paths": [source],
                "timeout_ms": null, "on_event": "__CHANNEL__:1"}),
        )
        .unwrap();
    let request = json!({"request": {"evaluationId": accepted["id"], "kinds": ["cv"], "replaceExisting": false}});
    let documents = fixture.call("generate_documents", request).unwrap();
    let loaded = fixture
        .call("load_evaluation", json!({"evaluation_id": accepted["id"]}))
        .unwrap();
    let run = loaded["runs"].as_array().unwrap().last().unwrap();
    assert_eq!(documents[0]["generationRunId"], run["id"]);
    assert_eq!(run["provider"], "local");
    assert_eq!(run["promptVersion"], documents::PROMPT_VERSION);
}
