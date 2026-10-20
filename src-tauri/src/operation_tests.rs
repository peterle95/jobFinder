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

fn app(root: &std::path::Path) -> tauri::App<tauri::test::MockRuntime> {
    tauri::test::mock_builder()
        .manage(Store::new(root.join("app"), root.join("webview")))
        .manage(Session::default())
        .manage(ActiveRuns::default())
        .invoke_handler(tauri::generate_handler![
            save_config, start_evaluation, retry_evaluation, cancel_active_evaluation,
            recalculate_evaluation, create_evaluation, load_evaluation,
            generate_documents, generate_documents_direct,
        ])
        .build(tauri::test::mock_context(tauri::test::noop_assets())).unwrap()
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
    let _environment = tests::ENGINE_ENV.lock().unwrap();
    std::env::set_var("JOBFINDER_FAKE_JEV", "success");
    std::env::set_var("JOBFINDER_FAKE_OPENCODE", "success");
    let root = tempfile::tempdir().unwrap();
    let mut config = setup::tests::fixture(root.path());
    config.db_port = 1;
    let app = app(root.path());
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let call = |cmd, body| session_tests::call(&window, cmd, body);
    assert_eq!(call("save_config", json!({"config": config})).unwrap()["status"], "ready");
    let accepted = call("start_evaluation", submit()).unwrap();
    let gate = Gate::new(&config, Phase::OutputReady);
    let generation = pending(&window, "generate_documents_direct", direct());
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
    std::env::remove_var("JOBFINDER_FAKE_JEV");
    std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
}
