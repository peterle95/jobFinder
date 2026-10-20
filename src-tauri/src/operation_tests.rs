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
        pauses.iter().position(|p| p.directory == config.working_directory && p.phase == phase)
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
            directory: config.working_directory.clone(), phase, entered, resume: wait,
        });
        Self { entered: receiver, resume: Some(resume), directory: config.working_directory.clone(), phase }
    }

    fn wait(&self) {
        self.entered.recv_timeout(Duration::from_secs(15)).expect("command did not reach the lifecycle gate");
    }

    fn open(mut self) {
        self.resume.take().unwrap().send(()).unwrap();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        PAUSES.lock().unwrap().retain(|p| p.directory != self.directory || p.phase != self.phase);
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
                captured.0.lock().unwrap().push(serde_json::from_str(body).unwrap());
            }
            true
        })
        .manage(events)
        .manage(Store::new(root.join("app"), root.join("webview")))
        .manage(Session::default())
        .manage(ActiveOperations::default())
        .invoke_handler(tauri::generate_handler![
            save_config, start_evaluation, retry_evaluation, cancel_active_evaluation,
            recalculate_evaluation, create_evaluation, load_evaluation,
            generate_documents, generate_documents_direct, save_generated_document,
        ])
        .build(tauri::test::mock_context(tauri::test::noop_assets())).unwrap()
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
        let environment = tests::ENGINE_ENV.lock().unwrap();
        std::env::set_var("JOBFINDER_FAKE_JEV", "success");
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        let root = tempfile::tempdir().unwrap();
        let mut config = setup::tests::fixture(root.path());
        config.db_port = 1;
        let app = app(root.path());
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        let fixture = Self { _environment: environment, _root: root, config, app, window };
        fixture.save_config();
        fixture
    }

    fn call(&self, command: &str, body: Value) -> Result<Value, Value> {
        session_tests::call(&self.window, command, body)
    }

    fn save_config(&self) {
        assert_eq!(self.call("save_config", json!({"config": self.config})).unwrap()["status"], "ready");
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
        let Ok(admin_url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; PostgreSQL operation IPC scenarios were not run.");
            return None;
        };
        let parsed = url::Url::parse(&admin_url).expect("invalid test admin URL");
        assert!(matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")), "test database must be local");
        let name = format!("jobfinder_operation_{}_{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        let admin = tauri::async_runtime::block_on(async {
            let options: sqlx::postgres::PgConnectOptions = admin_url.parse().expect("invalid test admin URL");
            let admin = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect_with(options).await.unwrap();
            sqlx::query(&format!("CREATE DATABASE \"{name}\"")).execute(&admin).await.unwrap();
            admin
        });
        fixture.config.db_host = parsed.host_str().unwrap().trim_matches(['[', ']']).into();
        fixture.config.db_port = parsed.port().unwrap_or(5432);
        fixture.config.db_user = parsed.username().into();
        fixture.config.db_name = name.clone();
        // This is the existing in-memory credential stand-in, never the user's OS store.
        secrets::set(&secrets::database(&fixture.config), parsed.password().unwrap_or("")).unwrap();
        fixture.save_config();
        let pool = tauri::async_runtime::block_on(storage::connect(&fixture.config)).unwrap();
        Some(Self { admin, pool, name })
    }

    fn sql(&self, query: &str) {
        tauri::async_runtime::block_on(sqlx::raw_sql(query).execute(&self.pool)).unwrap();
    }

    fn wait_for_blocked_write(&self) {
        // Observe only the fixture's scheduling, not product data. Content assertions use IPC.
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let blocked: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock')")
                        .fetch_one(&self.pool).await.unwrap();
                    if blocked { break; }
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
                .execute(&self.admin).await.unwrap();
            self.admin.close().await;
        });
    }
}

fn retry(evaluation: &Value) -> Value {
    json!({"evaluation_id": evaluation["id"], "prior_run_id": evaluation["reportRunId"],
        "timeout_ms": null, "on_event": "__CHANNEL__:2"})
}

fn generate(evaluation: &Value, replace: bool) -> Value {
    json!({"request": {"evaluationId": evaluation["id"], "kinds": ["cv"], "replaceExisting": replace}})
}

fn submit() -> Value {
    json!({"posting": "Requirements:\nRust systems experience", "paths": [],
        "timeout_ms": null, "on_event": "__CHANNEL__:1"})
}

fn direct() -> Value {
    json!({"request": {"posting": "Seeking a Rust developer", "paths": [], "kinds": ["cv"]}})
}

fn pending(window: &tauri::WebviewWindow<tauri::test::MockRuntime>, command: &'static str, body: Value)
    -> std::thread::JoinHandle<Result<Value, Value>>
{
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
        ("retry_evaluation", json!({"evaluation_id": accepted["id"], "prior_run_id": accepted["reportRunId"],
            "timeout_ms": null, "on_event": "__CHANNEL__:2"})),
        ("generate_documents_direct", direct()),
        ("generate_documents", json!({"request": {"evaluationId": "1", "kinds": ["cv"], "replaceExisting": false}})),
    ] {
        assert_eq!(call(command, body).unwrap_err()["code"], "conflict", "{command}");
    }
    let recalculated = call("recalculate_evaluation", json!({"evaluation_id": accepted["id"],
        "prior_run_id": accepted["reportRunId"], "confirmations": [{"criterionIndex": 0, "verdict": "have"}]})).unwrap();
    assert_eq!(recalculated["acceptedReport"]["score"], 100);
    assert_eq!(call("cancel_active_evaluation", json!({})).unwrap(), Value::Null);
    assert_eq!(call("cancel_active_evaluation", json!({})).unwrap(), Value::Null);
    assert_eq!(call("start_evaluation", submit()).unwrap_err()["code"], "conflict");
    gate.open();
    assert_eq!(generation.join().unwrap().unwrap_err()["code"], "cancelled");
    assert_eq!(call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), recalculated);
    assert_eq!(call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    assert_eq!(call("cancel_active_evaluation", json!({})).unwrap_err()["code"], "not_found");
}

#[test]
fn document_acceptance_keeps_exclusion_until_cleanup_settles() {
    let fixture = Fixture::new();
    let call = |cmd, body| fixture.call(cmd, body);
    let gate = Gate::new(&fixture.config, Phase::Accepting);
    let generation = pending(&fixture.window, "generate_documents_direct", direct());
    gate.wait();
    assert_eq!(call("cancel_active_evaluation", json!({})).unwrap_err()["code"], "not_found");
    assert_eq!(call("generate_documents_direct", direct()).unwrap_err()["code"], "conflict",
        "non-cancellable acceptance must still own cleanup");
    gate.open();
    assert_eq!(generation.join().unwrap().unwrap()[0]["kind"], "cv");
    assert_eq!(call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
}

#[test]
fn cancellation_after_valid_evaluation_output_discards_start_and_retry_results() {
    let fixture = Fixture::new();
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    for (command, request) in [("start_evaluation", submit()), ("retry_evaluation", retry(&accepted))] {
        let gate = Gate::new(&fixture.config, Phase::OutputReady);
        let operation = pending(&fixture.window, command, request);
        gate.wait();
        fixture.call("cancel_active_evaluation", json!({})).unwrap();
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap_err()["code"], "conflict");
        gate.open();
        let result = operation.join().unwrap().unwrap();
        assert_eq!(result["runs"].as_array().unwrap().last().unwrap()["lifecycle"], "cancelled");
        let events = fixture.app.state::<Events>();
        let events = events.0.lock().unwrap();
        let terminal = events.iter().rev().find(|event| event["type"] == "finished").unwrap();
        assert_eq!(terminal["lifecycle"], "cancelled");
        assert!(terminal["report"].is_null(), "late reports must not leak through terminal events");
        drop(events);
        if command == "start_evaluation" {
            assert_eq!(result["lifecycle"], "cancelled");
            assert!(result["acceptedReport"].is_null() && result["reportRunId"].is_null());
        } else {
            assert_eq!(result["acceptedReport"], accepted["acceptedReport"]);
            assert_eq!(result["reportRunId"], accepted["reportRunId"]);
            assert_eq!(result["runs"][0], accepted["runs"][0]);
        }
        assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": result["id"]})).unwrap(), result);
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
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
        ("retry_evaluation", json!({"evaluation_id": "session-expired", "prior_run_id": "old-run",
            "timeout_ms": null, "on_event": "__CHANNEL__:1"}), "not_found"),
        ("generate_documents", generate(&json!({"id": "1"}), false), "missing"),
        // Posting validation succeeds, but the complete document prompt exceeds the adapter bound.
        ("generate_documents_direct", json!({"request": {"posting": "x".repeat(1024 * 1024),
            "paths": [], "kinds": ["cv"]}}), "invalid"),
    ] {
        let error = fixture.call(command, request).unwrap_err();
        assert_eq!(error["code"], code, "{command}: {error}");
        assert!(!error.to_string().contains("PRIVATE"));
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    }
    for mode in ["failure", "incomplete"] {
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap_err()["code"], "invalid");
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
        std::env::set_var("JOBFINDER_FAKE_JEV", mode);
        for (command, request) in [("start_evaluation", submit()), ("retry_evaluation", retry(&accepted))] {
            let result = fixture.call(command, request).unwrap();
            let expected = if mode == "failure" { "failed" } else { "incomplete" };
            assert_eq!(result["runs"].as_array().unwrap().last().unwrap()["lifecycle"], expected);
            assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
        }
    }
}

#[cfg(windows)]
fn lock_frozen_snapshot(config: &Config) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let frozen = std::fs::read_dir(&config.working_directory).unwrap()
        .map(|entry| entry.unwrap().path()).find(|path| path.is_dir()).expect("frozen materialization");
    std::fs::OpenOptions::new().read(true).share_mode(0).open(frozen.join("snapshot-0.bin")).unwrap()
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
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap_err()["code"], "conflict");
    gate.open();
    let error = generation.join().unwrap().unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert_eq!(error["message"], "The document operation could not complete. Verify the working directory is writable and has available disk space, then retry.");
    drop(locked);
    // Keep the next command actually active while the failed command and its resources are dropped.
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let next = pending(&fixture.window, "generate_documents_direct", direct());
    gate.wait();
    assert_eq!(fixture.call("start_evaluation", submit()).unwrap_err()["code"], "conflict");
    fixture.call("cancel_active_evaluation", json!({})).unwrap();
    gate.open();
    assert_eq!(next.join().unwrap().unwrap_err()["code"], "cancelled");
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    assert_eq!(std::fs::read(source).unwrap(), b"Rust systems experience");
}

#[test]
fn postgres_evaluation_owns_the_slot_while_terminal_persistence_is_blocked() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else { return; };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
        .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap()).execute(&mut *transaction)).unwrap();
    let gate = Gate::new(&fixture.config, Phase::Accepting);
    let operation = pending(&fixture.window, "retry_evaluation", retry(&accepted));
    gate.wait();
    gate.open();
    database.wait_for_blocked_write();
    assert_eq!(fixture.call("cancel_active_evaluation", json!({})).unwrap_err()["code"], "not_found");
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap_err()["code"], "conflict");
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), accepted);
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let result = operation.join().unwrap().unwrap();
    assert_eq!(result["runs"].as_array().unwrap().len(), 2);
    assert_eq!(result["acceptedReport"], accepted["acceptedReport"]);
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    database.sql("CREATE FUNCTION reject_test_run() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE database detail'; END $$; CREATE TRIGGER reject_test_run BEFORE INSERT ON runs FOR EACH ROW EXECUTE FUNCTION reject_test_run()");
    let error = fixture.call("retry_evaluation", retry(&accepted)).unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert!(!error.to_string().contains("PRIVATE"));
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), result);
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    database.sql("DROP TRIGGER reject_test_run ON runs; DROP FUNCTION reject_test_run()");
    assert_eq!(fixture.call("retry_evaluation", retry(&accepted)).unwrap()["runs"].as_array().unwrap().len(), 3);
}

#[test]
fn postgres_terminal_event_precedes_recording_characterization() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else { return; };
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    fixture.app.state::<Events>().0.lock().unwrap().clear();
    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
        .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap()).execute(&mut *transaction)).unwrap();
    let operation = pending(&fixture.window, "retry_evaluation", retry(&accepted));
    database.wait_for_blocked_write();
    let events = fixture.app.state::<Events>().0.lock().unwrap().clone();
    assert_eq!(events.last().unwrap()["type"], "finished");
    assert_eq!(events.last().unwrap()["lifecycle"], "completed");
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), accepted,
        "characterize the success announcement before its Run is retained");
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let retained = operation.join().unwrap().unwrap();
    assert_eq!(retained["runs"].as_array().unwrap().len(), 2);

    // Fail after the Run insert, while recording its diagnostics in the same transaction.
    database.sql("CREATE FUNCTION reject_test_diagnostic() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE database detail'; END $$; CREATE TRIGGER reject_test_diagnostic BEFORE INSERT ON diagnostics FOR EACH ROW EXECUTE FUNCTION reject_test_diagnostic()");
    fixture.app.state::<Events>().0.lock().unwrap().clear();
    let error = fixture.call("retry_evaluation", retry(&accepted)).unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert!(!error.to_string().contains("PRIVATE"));
    let events = fixture.app.state::<Events>().0.lock().unwrap().clone();
    assert_eq!(events.last().unwrap()["type"], "finished");
    assert_eq!(events.last().unwrap()["lifecycle"], "completed",
        "characterize the success announcement even when terminal recording rolls back");
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), retained);
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
}

#[test]
fn postgres_generation_cancellation_and_failures_preserve_saved_edits_and_release_ownership() {
    let mut fixture = Fixture::new();
    let Some(database) = TestDatabase::new(&mut fixture) else { return; };
    let source = std::path::Path::new(&fixture.config.repository).join("cv.md");
    std::fs::write(&source, "Rust systems experience").unwrap();
    let mut request = submit();
    request["paths"] = json!([source]);
    let accepted = fixture.call("start_evaluation", request).unwrap();
    let documents = fixture.call("generate_documents", generate(&accepted, false)).unwrap();
    fixture.call("save_generated_document", json!({"evaluationId": accepted["id"],
        "documentId": documents[0]["id"], "content": "# User's saved edits"})).unwrap();
    let saved = fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap();
    let unaccepted = fixture.call("create_evaluation", submit()).unwrap();
    for (request, code) in [
        (generate(&accepted, false), "document_exists"),
        (generate(&json!({"id": "9223372036854775807"}), false), "not_found"),
        (generate(&unaccepted, false), "conflict"),
    ] {
        assert_eq!(fixture.call("generate_documents", request).unwrap_err()["code"], code);
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    }
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let generation = pending(&fixture.window, "generate_documents", generate(&accepted, true));
    gate.wait();
    fixture.call("cancel_active_evaluation", json!({})).unwrap();
    gate.open();
    assert_eq!(generation.join().unwrap().unwrap_err()["code"], "cancelled");
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), saved);
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    for mode in ["failure", "incomplete"] {
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", mode);
        assert_eq!(fixture.call("generate_documents", generate(&accepted, true)).unwrap_err()["code"], "invalid");
        assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), saved);
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    }
    #[cfg(windows)]
    {
        let gate = Gate::new(&fixture.config, Phase::Accepting);
        let generation = pending(&fixture.window, "generate_documents", generate(&accepted, true));
        gate.wait();
        let locked = lock_frozen_snapshot(&fixture.config);
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap_err()["code"], "conflict");
        gate.open();
        assert_eq!(generation.join().unwrap().unwrap_err()["code"], "unavailable");
        drop(locked);
        assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), saved);
        assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    }
    // A genuine database error after generation must retain the saved content and free only this owner.
    database.sql("CREATE FUNCTION reject_test_document() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'PRIVATE database detail'; END $$; CREATE TRIGGER reject_test_document BEFORE INSERT ON generated_documents FOR EACH ROW EXECUTE FUNCTION reject_test_document()");
    let mut transaction = tauri::async_runtime::block_on(database.pool.begin()).unwrap();
    tauri::async_runtime::block_on(sqlx::query("SELECT id FROM evaluations WHERE id = $1 FOR UPDATE")
        .bind(accepted["id"].as_str().unwrap().parse::<i64>().unwrap()).execute(&mut *transaction)).unwrap();
    let generation = pending(&fixture.window, "generate_documents", generate(&accepted, true));
    database.wait_for_blocked_write();
    assert_eq!(fixture.call("cancel_active_evaluation", json!({})).unwrap_err()["code"], "not_found");
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap_err()["code"], "conflict");
    tauri::async_runtime::block_on(transaction.commit()).unwrap();
    let error = generation.join().unwrap().unwrap_err();
    assert_eq!(error["code"], "unavailable");
    assert!(!error.to_string().contains("PRIVATE"));
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap(), saved);
    assert_eq!(fixture.call("generate_documents_direct", direct()).unwrap()[0]["kind"], "cv");
    database.sql("DROP TRIGGER reject_test_document ON generated_documents; DROP FUNCTION reject_test_document()");
    assert_eq!(fixture.call("generate_documents", generate(&accepted, true)).unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn discarded_session_retry_cannot_recreate_work_and_releases_its_ownership() {
    let mut fixture = Fixture::new();
    let accepted = fixture.call("start_evaluation", submit()).unwrap();
    let gate = Gate::new(&fixture.config, Phase::OutputReady);
    let operation = pending(&fixture.window, "retry_evaluation", retry(&accepted));
    gate.wait();
    let Some(_database) = TestDatabase::new(&mut fixture) else {
        gate.open();
        operation.join().unwrap().unwrap();
        return;
    };
    // Resolving the now-connected storage through IPC discards Session data.
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap_err()["code"], "not_found");
    gate.open();
    assert_eq!(operation.join().unwrap().unwrap_err()["code"], "not_found");
    fixture.config.db_port = 1;
    fixture.save_config();
    assert_eq!(fixture.call("load_evaluation", json!({"evaluation_id": accepted["id"]})).unwrap_err()["code"], "not_found");
    assert_eq!(fixture.call("start_evaluation", submit()).unwrap()["lifecycle"], "accepted");
}
