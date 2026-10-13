use crate::{setup::Config, setup::Diagnostic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{mpsc, watch},
};

pub const CONTRACT_VERSION: &str = "jobfinder.run.v1";
pub const DOCUMENTS_PROMPT_VERSION: &str = "documents.v2";
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PROMPT_BYTES: usize = 1024 * 1024;
const MAX_DIAGNOSTICS: usize = 1024;
const MAX_DIAGNOSTIC_BYTES: usize = 64 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq)]
struct Invocation {
    executable: PathBuf,
    current_directory: PathBuf,
    arguments: Vec<OsString>,
}

fn run_invocation(executable: &Path, working_directory: &Path) -> Invocation {
    Invocation {
        executable: executable.to_owned(),
        current_directory: working_directory.to_owned(),
        arguments: ["run", "--format", "json"]
            .into_iter()
            .map(Into::into)
            .collect(),
    }
}

fn version_invocation(executable: &Path) -> Invocation {
    Invocation {
        executable: executable.to_owned(),
        current_directory: executable.parent().unwrap_or(Path::new(".")).to_owned(),
        arguments: vec!["--version".into()],
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunRequest {
    pub prompt: String,
    pub source_paths: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunDiagnostic {
    pub stream: &'static str,
    pub content: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEvent {
    pub contract_version: &'static str,
    #[serde(flatten)]
    pub detail: RunEventDetail,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RunEventDetail {
    Started,
    RequirementsFiltered {
        filter: crate::evaluation::filter::FilterReport,
    },
    Activity {
        timestamp: u64,
        activity: &'static str,
    },
    Diagnostic {
        stream: &'static str,
        byte_length: usize,
    },
    Finished {
        lifecycle: &'static str,
        outcome: &'static str,
        exit_code: Option<i32>,
        resolved_model: Option<String>,
        effort: Option<String>,
        report: Option<Value>,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunOutput {
    pub contract_version: &'static str,
    pub lifecycle: &'static str,
    pub outcome: &'static str,
    pub exit_code: Option<i32>,
    pub resolved_model: Option<String>,
    pub effort: Option<String>,
    pub report: Option<Value>,
    pub documents: Option<Vec<GeneratedDocumentOutput>>,
    #[serde(skip_serializing)]
    pub diagnostics: Vec<RunDiagnostic>,
}

#[derive(Debug, Serialize)]
pub struct AdapterError {
    pub code: &'static str,
    pub message: &'static str,
}

fn adapter_error(code: &'static str, message: &'static str) -> AdapterError {
    AdapterError { code, message }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FinalPayload {
    contract_version: String,
    resolved_model: String,
    effort: String,
    documents: Option<Vec<GeneratedDocumentOutput>>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GeneratedDocumentOutput {
    pub kind: String,
    pub content: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawEvent {
    #[serde(rename = "type")]
    kind: String,
    timestamp: u64,
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(default)]
    part: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Default)]
struct ContractState {
    session_id: Option<String>,
    stdout_buffer: Vec<u8>,
    final_payload: Option<FinalPayload>,
    failure: Option<&'static str>,
    step_active: bool,
    saw_step_start: bool,
    saw_step_finish: bool,
}

impl ContractState {
    fn push_stdout<F>(&mut self, chunk: &[u8], publish: &mut F)
    where
        F: FnMut(RunEvent),
    {
        if self.stdout_buffer.len().saturating_add(chunk.len()) > MAX_LINE_BYTES {
            self.failure.get_or_insert("malformed_output");
            self.stdout_buffer.clear();
            return;
        }
        self.stdout_buffer.extend_from_slice(chunk);
        while let Some(newline) = self.stdout_buffer.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = self.stdout_buffer.drain(..=newline).collect();
            while line
                .last()
                .is_some_and(|byte| matches!(byte, b'\r' | b'\n'))
            {
                line.pop();
            }
            self.consume_line(&line, publish);
        }
    }

    fn finish_stdout<F>(&mut self, publish: &mut F)
    where
        F: FnMut(RunEvent),
    {
        if !self.stdout_buffer.is_empty() {
            let line = std::mem::take(&mut self.stdout_buffer);
            self.consume_line(&line, publish);
        }
    }

    fn consume_line<F>(&mut self, line: &[u8], publish: &mut F)
    where
        F: FnMut(RunEvent),
    {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let Ok(raw) = serde_json::from_slice::<RawEvent>(line) else {
            self.failure.get_or_insert("malformed_output");
            return;
        };
        if raw.session_id.trim().is_empty()
            || self
                .session_id
                .as_ref()
                .is_some_and(|session_id| session_id != &raw.session_id)
        {
            self.failure.get_or_insert("malformed_output");
            return;
        }
        self.session_id.get_or_insert(raw.session_id.clone());

        let activity = match raw.kind.as_str() {
            "step_start" if valid_part(&raw, "step-start") && !self.step_active => {
                self.step_active = true;
                self.saw_step_start = true;
                Some("stepStarted")
            }
            "step_finish" if valid_part(&raw, "step-finish") && self.step_active => {
                self.step_active = false;
                self.saw_step_finish = true;
                Some("stepFinished")
            }
            "tool_use" if valid_tool(&raw) && self.step_active => Some("toolUsed"),
            "reasoning" if valid_text_part(&raw, "reasoning") && self.step_active => {
                Some("reasoning")
            }
            "text" if valid_text_part(&raw, "text") && self.step_active => {
                self.consume_text(raw.part.as_ref().unwrap()["text"].as_str().unwrap());
                Some("text")
            }
            "error" if raw.part.is_none() && raw.error.as_ref().is_some_and(Value::is_object) => {
                self.failure.get_or_insert("provider_error");
                Some("error")
            }
            "step_start" | "step_finish" | "tool_use" | "reasoning" | "text" | "error" => {
                self.failure.get_or_insert("malformed_output");
                None
            }
            _ => {
                self.failure.get_or_insert("incompatible_output");
                None
            }
        };
        if let Some(activity) = activity {
            publish(event(RunEventDetail::Activity {
                timestamp: raw.timestamp,
                activity,
            }));
        }
    }

    fn consume_text(&mut self, text: &str) {
        let value = match serde_json::from_str::<Value>(text) {
            Ok(value) => value,
            Err(_) if text.contains("\"contractVersion\"") => {
                self.failure.get_or_insert("malformed_output");
                return;
            }
            Err(_) => return,
        };
        if !value
            .as_object()
            .is_some_and(|object| object.contains_key("contractVersion"))
        {
            return;
        }
        let Ok(payload) = serde_json::from_value::<FinalPayload>(value) else {
            self.failure.get_or_insert("malformed_output");
            return;
        };
        let valid_result = payload.documents.as_deref().is_some_and(valid_documents);
        if payload.contract_version != CONTRACT_VERSION {
            self.failure.get_or_insert("incompatible_output");
        } else if payload.resolved_model.trim().is_empty()
            || payload.resolved_model.len() > 256
            || payload.effort.trim().is_empty()
            || payload.effort.len() > 128
            || !valid_result
            || self.final_payload.is_some()
        {
            self.failure.get_or_insert("malformed_output");
        } else {
            self.final_payload = Some(payload);
        }
    }
}

fn valid_documents(documents: &[GeneratedDocumentOutput]) -> bool {
    documents.len() >= 1
        && documents.len() <= 2
        && documents.iter().all(|document| {
            matches!(document.kind.as_str(), "cv" | "cover_letter")
                && !document.content.trim().is_empty()
                && document.content.len() <= 1024 * 1024
        })
        && documents.iter().enumerate().all(|(index, document)| {
            documents[..index]
                .iter()
                .all(|prior| prior.kind != document.kind)
        })
}

fn valid_part(event: &RawEvent, expected: &str) -> bool {
    let Some(part) = event.part.as_ref().and_then(Value::as_object) else {
        return false;
    };
    event.error.is_none()
        && part.get("type").and_then(Value::as_str) == Some(expected)
        && part
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        && part.get("sessionID").and_then(Value::as_str) == Some(event.session_id.as_str())
        && part
            .get("messageID")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
}

fn valid_text_part(event: &RawEvent, expected: &str) -> bool {
    valid_part(event, expected)
        && event.part.as_ref().unwrap()["text"].is_string()
        && event.part.as_ref().unwrap()["time"]["end"].is_number()
}

fn valid_tool(event: &RawEvent) -> bool {
    valid_part(event, "tool")
        && event.part.as_ref().unwrap()["tool"].is_string()
        && matches!(
            event.part.as_ref().unwrap()["state"]["status"].as_str(),
            Some("completed" | "error")
        )
}

fn event(detail: RunEventDetail) -> RunEvent {
    RunEvent {
        contract_version: CONTRACT_VERSION,
        detail,
    }
}

enum ProcessResult {
    SpawnFailed,
    Finished {
        exit_code: Option<i32>,
        timed_out: bool,
        cancelled: bool,
        io_failed: bool,
        diagnostics_overflowed: bool,
        diagnostics: Vec<RunDiagnostic>,
    },
}

async fn wait_for_cancellation(cancellation: &mut Option<watch::Receiver<bool>>) {
    match cancellation {
        Some(cancellation) if !*cancellation.borrow() => {
            let _ = cancellation.changed().await;
        }
        Some(_) => {}
        None => std::future::pending::<()>().await,
    }
}

async fn terminate_process_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let mut taskkill = Command::new("taskkill");
        taskkill
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .creation_flags(0x08000000); // CREATE_NO_WINDOW
        let _ = tokio::time::timeout(Duration::from_secs(3), taskkill.status()).await;
    }
    let _ = child.kill().await;
}

async fn drain(
    mut reader: impl AsyncRead + Unpin,
    stream: &'static str,
    sender: mpsc::Sender<RunDiagnostic>,
) -> bool {
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => return false,
            Err(_) => return true,
            Ok(read) => {
                if sender
                    .send(RunDiagnostic {
                        stream,
                        content: buffer[..read].to_vec(),
                    })
                    .await
                    .is_err()
                {
                    return false;
                }
            }
        }
    }
}

async fn execute<F>(
    invocation: Invocation,
    input: Option<&[u8]>,
    timeout: Option<Duration>,
    mut cancellation: Option<watch::Receiver<bool>>,
    mut on_chunk: F,
) -> ProcessResult
where
    F: FnMut(&RunDiagnostic),
{
    let mut command = Command::new(&invocation.executable);
    command
        .args(&invocation.arguments)
        .current_dir(&invocation.current_directory)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let Ok(mut child) = command.spawn() else {
        return ProcessResult::SpawnFailed;
    };
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let stdin = child.stdin.take();
    let (sender, mut receiver) = mpsc::channel(16);
    let stdout_task = tokio::spawn(drain(stdout, "stdout", sender.clone()));
    let stderr_task = tokio::spawn(drain(stderr, "stderr", sender.clone()));
    drop(sender);
    let owned_input = input.map(<[u8]>::to_vec);
    let input_task = tokio::spawn(async move {
        let Some(mut stdin) = stdin else {
            // Version checks deliberately have no input pipe.
            return false;
        };
        let result = if let Some(input) = owned_input {
            stdin.write_all(&input).await
        } else {
            Ok(())
        };
        result.is_err() || stdin.shutdown().await.is_err()
    });
    let status_task = tokio::spawn(async move {
        let timeout_wait = async {
            if let Some(timeout) = timeout {
                tokio::time::sleep(timeout).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::pin!(timeout_wait);
        tokio::select! {
            biased;
            _ = wait_for_cancellation(&mut cancellation) => {
                terminate_process_tree(&mut child).await;
                let _ = child.wait().await;
                (None, false, true)
            }
            _ = &mut timeout_wait => {
                terminate_process_tree(&mut child).await;
                let _ = child.wait().await;
                (None, true, false)
            }
            status = child.wait() => (status.ok().and_then(|status| status.code()), false, false),
        }
    });

    let mut diagnostics = Vec::new();
    let mut diagnostic_bytes = 0_usize;
    let mut overflow = false;
    while let Some(diagnostic) = receiver.recv().await {
        if diagnostics.len() >= MAX_DIAGNOSTICS
            || diagnostic_bytes.saturating_add(diagnostic.content.len()) > MAX_DIAGNOSTIC_BYTES
        {
            overflow = true;
            continue;
        }
        on_chunk(&diagnostic);
        diagnostic_bytes += diagnostic.content.len();
        diagnostics.push(diagnostic);
    }
    let (stdout_result, stderr_result) = tokio::join!(stdout_task, stderr_task);
    let input_failed = input_task.await.unwrap_or(true);
    let output_failed = stdout_result.unwrap_or(true) || stderr_result.unwrap_or(true);
    let (exit_code, timed_out, cancelled) = status_task.await.unwrap_or((None, false, false));
    ProcessResult::Finished {
        exit_code,
        timed_out,
        cancelled,
        io_failed: input_failed || output_failed,
        diagnostics_overflowed: overflow,
        diagnostics,
    }
}

fn native_executable(path: &Path) -> bool {
    path.is_absolute() && path.is_file()
        && (!cfg!(windows) || path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe")))
}

fn npm_executable(bin: &Path) -> Option<PathBuf> {
    let package = if cfg!(target_arch = "aarch64") { "opencode-windows-arm64" } else { "opencode-windows-x64" };
    [bin.join("opencode.exe"),
     bin.join("node_modules/@opencode/cli/bin/opencode.exe"),
     bin.join("node_modules/opencode-ai/bin/opencode.exe"),
     bin.join("node_modules").join(package).join("bin/opencode.exe"),
     bin.join("node_modules/opencode-ai/node_modules").join(package).join("bin/opencode.exe")]
        .into_iter().find(|path| native_executable(path))
}

#[cfg(all(test, windows))]
#[test]
fn npm_discovery_finds_native_package_without_executing_shell_wrappers() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("opencode.cmd"), b"do not execute").unwrap();
    assert!(npm_executable(temp.path()).is_none());
    assert!(!native_executable(&temp.path().join("opencode.cmd")));
    let package = if cfg!(target_arch = "aarch64") { "opencode-windows-arm64" } else { "opencode-windows-x64" };
    let native = temp.path().join("node_modules/opencode-ai/node_modules").join(package).join("bin/opencode.exe");
    std::fs::create_dir_all(native.parent().unwrap()).unwrap();
    std::fs::write(&native, b"fixture").unwrap();
    assert_eq!(npm_executable(temp.path()), Some(native));
    // npm's postinstall-selected entry may be the baseline binary on non-AVX2 CPUs.
    let installed = temp.path().join("node_modules/opencode-ai/bin/opencode.exe");
    std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
    std::fs::write(&installed, b"selected native binary").unwrap();
    assert_eq!(npm_executable(temp.path()), Some(installed));
    // Current package rename: @opencode/cli (opencode-ai is legacy).
    let current = temp.path().join("node_modules/@opencode/cli/bin/opencode.exe");
    std::fs::create_dir_all(current.parent().unwrap()).unwrap();
    std::fs::write(&current, b"current native binary").unwrap();
    assert!(native_executable(&current));
    assert!(!native_executable(Path::new("opencode.exe")));
}

async fn executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("JOBFINDER_OPENCODE_PATH") {
        let path = PathBuf::from(path);
        // An explicit broken override must not silently select a different executable.
        return native_executable(&path).then_some(path);
    }
    let name = if cfg!(windows) {
        "opencode.exe"
    } else {
        "opencode"
    };
    let on_path = std::env::var_os("PATH").and_then(|value| {
        std::env::split_paths(&value)
            .filter(|path| path.is_absolute())
            .map(|path| path.join(name))
            .find(|path| native_executable(path))
    });
    if on_path.is_some() { return on_path; }
    if cfg!(windows) {
        let mut bins = Vec::new();
        if let Some(prefix) = std::env::var_os("NPM_CONFIG_PREFIX") { bins.push(PathBuf::from(prefix)); }
        if let Some(data) = std::env::var_os("APPDATA") { bins.push(PathBuf::from(data).join("npm")); }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") { bins.push(PathBuf::from(local).join("npm")); }
        if let Some(programs) = std::env::var_os("ProgramFiles") { bins.push(PathBuf::from(programs).join("nodejs")); }
        if let Some(path) = std::env::var_os("PATH") { bins.extend(std::env::split_paths(&path).filter(|path| path.is_absolute())); }
        if let Some(path) = bins.iter().find_map(|bin| npm_executable(bin)) { return Some(path); }
        let system = PathBuf::from(std::env::var_os("SystemRoot")?).join("System32");
        if !system.is_absolute() { return None; }
        let invocation = Invocation { executable: system.join("where.exe"), current_directory: system, arguments: vec!["opencode.exe".into()] };
        if let ProcessResult::Finished { exit_code: Some(0), timed_out: false, io_failed: false, diagnostics_overflowed: false, diagnostics, .. } = execute(invocation, None, Some(DISCOVERY_TIMEOUT), None, |_| {}).await {
            let bytes: Vec<u8> = diagnostics.iter().filter(|chunk| chunk.stream == "stdout").flat_map(|chunk| chunk.content.iter().copied()).collect();
            return String::from_utf8(bytes).ok()?.lines().map(|line| PathBuf::from(line.trim())).find(|path| native_executable(path));
        }
    }
    None
}

async fn compatibility(
    executable: &Path,
    cancellation: Option<watch::Receiver<bool>>,
) -> Result<Vec<RunDiagnostic>, (&'static str, Vec<RunDiagnostic>)> {
    match execute(
        version_invocation(executable),
        None,
        Some(VERSION_TIMEOUT),
        cancellation,
        |_| {},
    )
    .await
    {
        ProcessResult::SpawnFailed => Err(("spawn_failed", Vec::new())),
        ProcessResult::Finished {
            exit_code,
            timed_out,
            cancelled,
            io_failed,
            diagnostics_overflowed,
            diagnostics,
        } => {
            let version = diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.stream == "stdout")
                .flat_map(|diagnostic| diagnostic.content.iter().copied())
                .collect::<Vec<_>>();
            if cancelled {
                Err(("cancelled", diagnostics))
            } else if timed_out {
                Err(("timed_out", diagnostics))
            } else if io_failed || diagnostics_overflowed || exit_code != Some(0) {
                Err(("process_failed", diagnostics))
            } else if std::str::from_utf8(&version)
                .map(str::trim)
                .is_ok_and(|version| !version.is_empty())
            {
                // ponytail: any non-empty --version is accepted; the run-event
                // contract below still fails closed on incompatible output.
                Ok(diagnostics)
            } else {
                Err(("incompatible_version", diagnostics))
            }
        }
    }
}

pub async fn diagnostic() -> Diagnostic {
    #[cfg(test)]
    if let Ok(mode) = std::env::var("JOBFINDER_FAKE_OPENCODE") {
        return Diagnostic { id: "opencode", status: if mode == "missing" { "missing" } else { "ready" }, message: "OpenCode test adapter." };
    }
    let Some(executable) = executable().await else {
        return Diagnostic {
            id: "opencode",
            status: "missing",
            message: "OpenCode was not found via JOBFINDER_OPENCODE_PATH, PATH, npm bins, or where.exe. Install with npm install -g opencode-ai, or set JOBFINDER_OPENCODE_PATH to the native executable, then restart. Shell wrappers are not executed; jobFinder never installs dependencies.",
        };
    };
    match compatibility(&executable, None).await {
        Ok(_) => Diagnostic {
            id: "opencode",
            status: "ready",
            message: "OpenCode responded to the version check. Model/provider configuration remains external and is inherited when a Run starts.",
        },
        Err(("incompatible_version", _)) => Diagnostic {
            id: "opencode",
            status: "invalid",
            message: "OpenCode is installed but returned an empty version string. Repair the install and retry; jobFinder fails closed on unreadable CLI output.",
        },
        Err(("process_failed", _)) => Diagnostic {
            id: "opencode",
            status: "invalid",
            message: "OpenCode --version exited unsuccessfully. Repair or reinstall OpenCode and retry. Output is withheld.",
        },
        Err(("timed_out", _)) => Diagnostic {
            id: "opencode",
            status: "unavailable",
            message: "OpenCode was found but its version check exceeded 15 seconds. It may be busy starting up; retry Check saved settings. A timeout does not mean OpenCode needs reinstalling.",
        },
        Err(_) => Diagnostic {
            id: "opencode",
            status: "unavailable",
            message: "OpenCode could not complete the bounded compatibility check. Check executable permissions, reinstall OpenCode, and retry.",
        },
    }
}

/// Fixed prompt for direct tailored drafts (no Evaluation). Same grounding
/// rules as Generated Documents but without an accepted report: OpenCode must
/// read only the temporary frozen files, mirror posting language only where
/// frozen evidence supports it, and never invent facts.
pub fn documents_prompt_direct(
    posting: &str,
    frozen_dir: &str,
    sources: &[(String, String)],
    kinds: &[String],
) -> String {
    let mut prompt = String::from(
        "Generate tailored application documents for THIS posting from the candidate's frozen career materials; do not produce a generic CV. Use only the frozen files listed below; they are read-only. Do not write, edit, rename, or create any files. Every bullet must be traceable to a frozen file: never invent employers, dates, metrics, skills, or tools. Mirror the posting's language and foreground the experience most relevant to it, but only where frozen evidence supports it. Silently omit anything the materials do not support; never list lacking items as weaknesses. CV: single-column Markdown for ATS parsers - only headings, plain paragraphs, and bullet lists; no tables, columns, text boxes, graphics, embedded HTML, or headers/footers. Sections: header (contact details from sources only), 2-3 line tailored summary mirroring the posting, skills bullets matching the posting, experience with relevant bullets only, education. About 600-800 words. Cover letter: concise, motivation plus the top 2-3 strengths evidenced in the materials; at most one gap may be acknowledged honestly. Return Markdown only in exactly one final JSON payload with contractVersion jobfinder.run.v1, resolvedModel, effort, and documents [{ kind (cv|cover_letter), content }]. Do not include report. Return exactly the requested kinds once each.\nPosting:\n",
    );
    prompt.push_str("Prompt version: ");
    prompt.push_str(DOCUMENTS_PROMPT_VERSION);
    prompt.push('\n');
    prompt.push_str(posting);
    prompt.push_str("\nFrozen directory:\n");
    prompt.push_str(frozen_dir);
    prompt.push_str("\nFrozen files (relative filenames):\n");
    for (_, frozen) in sources {
        prompt.push_str(frozen);
        prompt.push('\n');
    }
    prompt.push_str("Requested document kinds:\n");
    for kind in kinds {
        prompt.push_str("- ");
        prompt.push_str(kind);
        prompt.push('\n');
    }
    prompt
}

/// Fixed prompt for Generated Documents. It passes a compact accepted-report
/// summary (score, recommendation, strengths, and per-criterion title, weight,
/// status, rationale, and qualification verdict) plus frozen relative
/// filenames; OpenCode must read only the temporary frozen files and return
/// Markdown in the document envelope.
pub fn documents_prompt(
    posting: &str,
    accepted_report: &Value,
    frozen_dir: &str,
    sources: &[(String, String)],
    kinds: &[String],
) -> String {    let criteria = accepted_report
        .get("criteria")
        .and_then(Value::as_array)
        .map(|criteria| {
            criteria
                .iter()
                .map(|criterion| {
                    serde_json::json!({
                        "title": criterion.get("title"),
                        "weight": criterion.get("weight"),
                        "status": criterion.get("status"),
                        "rationale": criterion.get("rationale"),
                        "qualification": criterion.get("qualification"),
                    })
                })
                .collect::<Vec<_>>()
        });
    let accepted_report = serde_json::json!({
        "score": accepted_report.get("score"),
        "recommendation": accepted_report.get("recommendation"),
        "strengths": accepted_report.get("strengths"),
        "criteria": criteria,
    });
    let mut prompt = String::from(
        "Generate tailored application documents from the accepted Evaluation for THIS posting; do not produce a generic CV. Use only the frozen files listed below; they are read-only. Do not write, edit, rename, or create any files. Every bullet must be traceable to a frozen file: never invent employers, dates, metrics, skills, or tools. Foreground evidence for high-weight meets and partially_meets criteria first (weight descending; confirmed have before partially-have), mirroring posting language only where frozen evidence supports it. Silently omit have-not, misses, conflicts, and unknown items from the CV; never list lacking items as weaknesses. CV: single-column Markdown for ATS parsers - only headings, plain paragraphs, and bullet lists; no tables, columns, text boxes, graphics, embedded HTML, or headers/footers. Sections: header (contact details from sources only), 2-3 line tailored summary mirroring the posting, skills bullets matching the posting, experience with relevant bullets only, education. About 600-800 words. Cover letter: concise, motivation plus the top 2-3 strengths; at most one gap may be acknowledged honestly. Return Markdown only in exactly one final JSON payload with contractVersion jobfinder.run.v1, resolvedModel, effort, and documents [{ kind (cv|cover_letter), content }]. Do not include report. Return exactly the requested kinds once each.\nPosting:\n",
    );
    prompt.push_str("Prompt version: ");
    prompt.push_str(DOCUMENTS_PROMPT_VERSION);
    prompt.push('\n');
    prompt.push_str(posting);
    prompt.push_str("\nAccepted report:\n");
    prompt.push_str(&accepted_report.to_string());
    prompt.push_str("\nFrozen directory:\n");
    prompt.push_str(frozen_dir);
    prompt.push_str("\nFrozen files (relative filenames):\n");
    for (_, frozen) in sources {
        prompt.push_str(frozen);
        prompt.push('\n');
    }
    prompt.push_str("Requested document kinds:\n");
    for kind in kinds {
        prompt.push_str("- ");
        prompt.push_str(kind);
        prompt.push('\n');
    }
    prompt
}

fn fake_output(mode: &str, prompt: &str) -> RunOutput {
    if mode == "failure" {
        return failed_output("process_failed", Some(1), Vec::new());
    }
    let documents = if prompt.contains("Requested document kinds:") {
        Some(
            ["cv", "cover_letter"]
                .into_iter()
                .filter(|kind| prompt.contains(&format!("- {kind}\n")))
                .map(|kind| GeneratedDocumentOutput {
                    kind: kind.into(),
                    content: format!(
                        "# Fake {}\n\nGenerated from frozen snapshots.",
                        kind.replace('_', " ")
                    ),
                })
                .collect(),
        )
    } else {
        return failed_output("malformed_output", None, Vec::new());
    };
    RunOutput {
        contract_version: CONTRACT_VERSION,
        lifecycle: "completed",
        outcome: "completed",
        exit_code: Some(0),
        resolved_model: Some("fake-model".into()),
        effort: Some("low".into()),
        report: None,
        documents,
        diagnostics: vec![RunDiagnostic {
            stream: "stdout",
            content: b"fake".to_vec(),
        }],
    }
}

pub async fn run<F>(
    config: &Config,
    request: RunRequest,
    publish: F,
) -> Result<RunOutput, AdapterError>
where
    F: FnMut(RunEvent),
{
    if request.prompt.trim().is_empty()
        || request.prompt.len() > MAX_PROMPT_BYTES
        || request.source_paths.len() > 64
        || request
            .source_paths
            .iter()
            .any(|path| path.trim().is_empty() || path.len() > 32_768)
        || request.timeout_ms == Some(0)
    {
        return Err(adapter_error(
            "invalid",
            "The OpenCode Run request is invalid. Provide a nonempty prompt up to 1 MiB, at most 64 source identities, and a positive optional timeout.",
        ));
    }
    let source_paths = crate::sources::authorize(
        config,
        &request
            .source_paths
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>(),
    )
    .map_err(|_| {
        adapter_error(
            "denied",
            "A Run source identity is outside the saved source boundary or no longer valid. Review the selected sources and retry.",
        )
    })?
    .iter()
    .map(|path| crate::setup::display_path(path))
    .collect();
    run_inner(
        config,
        &request.prompt,
        request.timeout_ms.map(Duration::from_millis),
        source_paths,
        None,
        publish,
    )
    .await
}

/// Orchestrated document path: sources are already frozen snapshots, so
/// filesystem re-authorization is skipped. Identities are used only for
/// Evidence provenance validation. Prompt/timeout validation is shared.
pub async fn run_trusted<F>(
    config: &Config,
    prompt: &str,
    timeout_ms: Option<u64>,
    trusted_sources: Vec<String>,
    cancellation: Option<watch::Receiver<bool>>,
    publish: F,
) -> Result<RunOutput, AdapterError>
where
    F: FnMut(RunEvent),
{
    if prompt.trim().is_empty()
        || prompt.len() > MAX_PROMPT_BYTES
        || trusted_sources.len() > 64
        || trusted_sources
            .iter()
            .any(|path| path.trim().is_empty() || path.len() > 32_768)
        || timeout_ms == Some(0)
    {
        return Err(adapter_error(
            "invalid",
            "The OpenCode Run request is invalid. Provide a nonempty prompt up to 1 MiB, at most 64 source identities, and a positive optional timeout.",
        ));
    }
    run_inner(
        config,
        prompt,
        timeout_ms.map(Duration::from_millis),
        trusted_sources,
        cancellation,
        publish,
    )
    .await
}

async fn run_inner<F>(
    config: &Config,
    prompt: &str,
    timeout: Option<Duration>,
    _source_paths: Vec<String>,
    mut cancellation: Option<watch::Receiver<bool>>,
    mut publish: F,
) -> Result<RunOutput, AdapterError>
where
    F: FnMut(RunEvent),
{
    publish(event(RunEventDetail::Started));
    // Test seam: deterministic fake without a live provider. Production never
    // sets JOBFINDER_FAKE_OPENCODE; E2E tests set success/failure.
    if let Ok(mode) = std::env::var("JOBFINDER_FAKE_OPENCODE") {
        if mode == "success" || mode == "failure" {
            let output = fake_output(&mode, prompt);
            publish(event(RunEventDetail::Activity {
                timestamp: 0,
                activity: "text",
            }));
            publish(finished_event(&output));
            return Ok(output);
        }
        if mode == "incomplete" {
            let output = RunOutput {
                contract_version: CONTRACT_VERSION,
                lifecycle: "incomplete",
                outcome: "incomplete_output",
                exit_code: Some(0),
                resolved_model: None,
                effort: None,
                report: None,
                documents: None,
                diagnostics: Vec::new(),
            };
            publish(finished_event(&output));
            return Ok(output);
        }
        if mode == "late" {
            publish(event(RunEventDetail::Activity {
                timestamp: 0,
                activity: "text",
            }));
            wait_for_cancellation(&mut cancellation).await;
            tokio::time::sleep(Duration::from_millis(25)).await;
            // Test seam: emulate a non-cooperative process that reports a
            // valid result after cancellation was requested.
            let output = fake_output("success", prompt);
            publish(finished_event(&output));
            return Ok(output);
        }
    }
    let Some(executable) = executable().await else {
        let output = failed_output("unavailable", None, Vec::new());
        publish(finished_event(&output));
        return Ok(output);
    };
    if let Err((outcome, diagnostics)) = compatibility(&executable, cancellation.clone()).await {
        if outcome == "cancelled" {
            let output = cancelled_output(diagnostics);
            publish(finished_event(&output));
            return Ok(output);
        }
        let output = failed_output(outcome, None, diagnostics);
        publish(finished_event(&output));
        return Ok(output);
    }
    let mut state = ContractState::default();
    let process = execute(
        run_invocation(&executable, Path::new(&config.working_directory)),
        Some(prompt.as_bytes()),
        timeout,
        cancellation,
        |diagnostic| {
            publish(event(RunEventDetail::Diagnostic {
                stream: diagnostic.stream,
                byte_length: diagnostic.content.len(),
            }));
            if diagnostic.stream == "stdout" {
                state.push_stdout(&diagnostic.content, &mut publish);
            }
        },
    )
    .await;
    state.finish_stdout(&mut publish);
    let output = match process {
        ProcessResult::SpawnFailed => failed_output("spawn_failed", None, Vec::new()),
        ProcessResult::Finished {
            exit_code,
            timed_out,
            cancelled,
            io_failed,
            diagnostics_overflowed,
            diagnostics,
        } => finish(
            state,
            exit_code,
            timed_out,
            cancelled,
            io_failed,
            diagnostics_overflowed,
            diagnostics,
        ),
    };
    publish(finished_event(&output));
    Ok(output)
}

pub fn finished_event(output: &RunOutput) -> RunEvent {
    RunEvent {
        contract_version: output.contract_version,
        detail: RunEventDetail::Finished {
            lifecycle: output.lifecycle,
            outcome: output.outcome,
            exit_code: output.exit_code,
            resolved_model: output.resolved_model.clone(),
            effort: output.effort.clone(),
            report: output.report.clone(),
        },
    }
}

fn finish(
    mut state: ContractState,
    exit_code: Option<i32>,
    timed_out: bool,
    cancelled: bool,
    io_failed: bool,
    diagnostics_overflowed: bool,
    diagnostics: Vec<RunDiagnostic>,
) -> RunOutput {
    let (lifecycle, outcome) = if cancelled {
        ("cancelled", "cancelled")
    } else if timed_out {
        ("failed", "timed_out")
    } else if exit_code != Some(0) {
        ("failed", "process_failed")
    } else if io_failed {
        ("failed", "io_failed")
    } else if diagnostics_overflowed {
        ("failed", "diagnostics_overflow")
    } else if let Some(failure) = state.failure {
        ("failed", failure)
    } else if state.final_payload.is_none()
        || !state.saw_step_start
        || !state.saw_step_finish
        || state.step_active
    {
        ("incomplete", "incomplete_output")
    } else {
        ("completed", "completed")
    };
    let payload = if outcome == "completed" {
        state.final_payload.take()
    } else {
        None
    };
    let (resolved_model, effort, documents) = match payload {
        Some(payload) => (
            Some(payload.resolved_model),
            Some(payload.effort),
            payload.documents,
        ),
        None => (None, None, None),
    };
    RunOutput {
        contract_version: CONTRACT_VERSION,
        lifecycle,
        outcome,
        exit_code,
        resolved_model,
        effort,
        report: None,
        documents,
        diagnostics,
    }
}

pub fn cancelled_output(diagnostics: Vec<RunDiagnostic>) -> RunOutput {
    RunOutput {
        contract_version: CONTRACT_VERSION,
        lifecycle: "cancelled",
        outcome: "cancelled",
        exit_code: None,
        resolved_model: None,
        effort: None,
        report: None,
        documents: None,
        diagnostics,
    }
}

fn failed_output(
    outcome: &'static str,
    exit_code: Option<i32>,
    diagnostics: Vec<RunDiagnostic>,
) -> RunOutput {
    RunOutput {
        contract_version: CONTRACT_VERSION,
        lifecycle: "failed",
        outcome,
        exit_code,
        resolved_model: None,
        effort: None,
        report: None,
        documents: None,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluation::{aggregated_score, normalize_accepted_report};
    use serde_json::json;

    fn text_event(text: String) -> Vec<u8> {
        event_bytes(json!({
            "type": "text",
            "timestamp": 10,
            "sessionID": "session-1",
            "part": {
                "id": "part-1",
                "sessionID": "session-1",
                "messageID": "message-1",
                "type": "text",
                "text": text,
                "time": { "start": 1, "end": 2 }
            }
        }))
    }

    fn step_event(kind: &str, part_type: &str) -> Vec<u8> {
        event_bytes(json!({
            "type": kind,
            "timestamp": 10,
            "sessionID": "session-1",
            "part": {
                "id": format!("part-{kind}"),
                "sessionID": "session-1",
                "messageID": "message-1",
                "type": part_type
            }
        }))
    }

    fn run_events(texts: &[String]) -> Vec<u8> {
        let mut stream = step_event("step_start", "step-start");
        for text in texts {
            stream.extend(text_event(text.clone()));
        }
        stream.extend(step_event("step_finish", "step-finish"));
        stream
    }

    fn event_bytes(value: Value) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&value).unwrap();
        bytes.push(b'\n');
        bytes
    }

    fn fixture_output(
        stdout: &[Vec<u8>],
        stderr: &[Vec<u8>],
        exit_code: Option<i32>,
        timed_out: bool,
    ) -> RunOutput {
        let mut state = ContractState::default();
        for chunk in stdout {
            state.push_stdout(chunk, &mut |_| {});
        }
        state.finish_stdout(&mut |_| {});
        let diagnostics = stdout
            .iter()
            .map(|content| RunDiagnostic {
                stream: "stdout",
                content: content.clone(),
            })
            .chain(stderr.iter().map(|content| RunDiagnostic {
                stream: "stderr",
                content: content.clone(),
            }))
            .collect();
        finish(
            state,
            exit_code,
            timed_out,
            false,
            false,
            false,
            diagnostics,
        )
    }

    fn payload(version: &str) -> Value {
        json!({
            "contractVersion": version,
            "resolvedModel": "provider/model",
            "effort": "high",
            "report": {
                "score": 82,
                "recommendation": "Strong match",
                "criteria": [{
                    "title": "Relevant delivery",
                    "weight": 100,
                    "status": "meets",
                    "rationale": "The selected source supports the requirement.",
                    "evidence": [{
                        "kind": "local",
                        "source": "career/profile.md",
                        "excerpt": "Built and shipped the product.",
                        "url": null
                    }]
                }],
                "strengths": ["Relevant delivery experience"],
                "gaps": [],
                "uncertainty": [],
                "conflicts": [],
                "actions": ["Confirm scope in interview"],
                "sources": [{ "title": "Role", "url": "https://example.test/role" }]
            }
        })
    }

    fn documents_payload() -> Value {
        json!({
            "contractVersion": CONTRACT_VERSION,
            "resolvedModel": "provider/model",
            "effort": "high",
            "documents": [
                { "kind": "cv", "content": "# CV" },
                { "kind": "cover_letter", "content": "# Letter" }
            ]
        })
    }

    fn transport_payload(version: &str) -> Value {
        let mut value = documents_payload();
        value["contractVersion"] = json!(version);
        value
    }

    #[test]
    fn invocation_is_pinned_uses_the_saved_directory_and_keeps_prompt_off_arguments() {
        let invocation = run_invocation(Path::new(r"C:\bin\opencode.exe"), Path::new(r"C:\work"));
        assert_eq!(invocation.executable, Path::new(r"C:\bin\opencode.exe"));
        assert_eq!(invocation.current_directory, Path::new(r"C:\work"));
        assert_eq!(
            invocation.arguments,
            vec![
                OsString::from("run"),
                OsString::from("--format"),
                OsString::from("json")
            ]
        );
    }

    #[tokio::test]
    #[ignore = "requires an installed native OpenCode, no provider calls"]
    async fn installed_opencode_readiness_survives_repeated_checks() {
        let executable = executable().await.expect("OpenCode must be installed");
        for attempt in 1..=5 {
            let started = std::time::Instant::now();
            let results = tokio::join!(compatibility(&executable, None), compatibility(&executable, None));
            for result in [results.0, results.1] {
                let outcome = match &result {
                    Ok(_) => "ready",
                    Err((outcome, _)) => outcome,
                };
                println!("OpenCode check {attempt}: {outcome}, {} ms", started.elapsed().as_millis());
                assert!(result.is_ok(), "Installed OpenCode became unavailable: {outcome}");
            }
        }
    }

    #[tokio::test]
    #[ignore = "requires an installed OpenCode and authenticated provider"]
    async fn installed_opencode_generates_documents_without_configuration() {
        let working = tempfile::tempdir().unwrap();
        std::fs::write(
            working.path().join("profile.md"),
            "Alex Example is a software developer with three years of Rust experience.",
        ).unwrap();
        let config = Config {
            schema_version: 2,
            repository: String::new(),
            working_directory: working.path().to_string_lossy().into_owned(),
            career_material_paths: Vec::new(),
            db_host: String::new(),
            db_port: 5432,
            db_name: String::new(),
            db_user: String::new(),
            password_env: String::new(),
            decision_provider: crate::setup::DECISION_PROVIDER_JEV.into(),
            decision_endpoint: crate::setup::DECISION_ENDPOINT_JEV.into(),
            community_consent_endpoint: None,
        };
        let prompt = documents_prompt(
            "Seeking a Rust software developer. Keep both documents brief.",
            &json!({"score": 100, "recommendation": "Strong match"}),
            &config.working_directory,
            &[("profile.md".into(), "profile.md".into())],
            &["cv".into(), "cover_letter".into()],
        );
        let output = run_trusted(
            &config, &prompt, Some(90_000), vec!["profile.md".into()], None, |_| {},
        ).await.unwrap();
        assert_eq!(output.outcome, "completed");
        let documents = output.documents.unwrap();
        assert_eq!(documents.len(), 2);
        for kind in ["cv", "cover_letter"] {
            assert!(documents.iter().any(|document| document.kind == kind && document.content.contains("Alex")));
        }
    }

    #[test]
    fn supported_fixture_produces_only_a_validated_completed_contract() {
        let stream = run_events(&[
            "I will prepare the report without exposing raw transport.".into(),
            transport_payload(CONTRACT_VERSION).to_string(),
        ]);
        let split = vec![stream[..17].to_vec(), stream[17..].to_vec()];
        let output = fixture_output(&split, &[vec![0, 255]], Some(0), false);

        assert_eq!(output.lifecycle, "completed");
        assert_eq!(output.outcome, "completed");
        assert_eq!(output.resolved_model.as_deref(), Some("provider/model"));
        assert_eq!(output.effort.as_deref(), Some("high"));
        assert_eq!(output.documents.as_ref().unwrap()[0].content, "# CV");
        assert!(output.report.is_none());
        assert_eq!(output.diagnostics.len(), 3);
        assert_eq!(output.diagnostics[2].content, vec![0, 255]);
    }

    #[test]
    fn malformed_unsupported_incomplete_exit_and_timeout_results_fail_closed() {
        let malformed = fixture_output(&[b"{broken\n".to_vec()], &[], Some(0), false);
        assert_eq!(
            (malformed.lifecycle, malformed.outcome),
            ("failed", "malformed_output")
        );

        let unsupported = fixture_output(
            &[run_events(&[
                transport_payload("jobfinder.run.v2").to_string()
            ])],
            &[],
            Some(0),
            false,
        );
        assert_eq!(unsupported.outcome, "incompatible_output");

        let unknown = fixture_output(
            &[event_bytes(json!({
                "type": "future_event", "timestamp": 1, "sessionID": "session-1"
            }))],
            &[],
            Some(0),
            false,
        );
        assert_eq!(unknown.outcome, "incompatible_output");

        let incomplete = fixture_output(&[], &[], Some(0), false);
        assert_eq!(
            (incomplete.lifecycle, incomplete.outcome),
            ("incomplete", "incomplete_output")
        );

        let valid = run_events(&[transport_payload(CONTRACT_VERSION).to_string()]);
        let failed = fixture_output(&[valid.clone()], &[], Some(9), false);
        assert_eq!(
            (failed.outcome, failed.exit_code),
            ("process_failed", Some(9))
        );
        assert!(failed.report.is_none());

        let timed_out = fixture_output(&[valid], &[], None, true);
        assert_eq!(timed_out.outcome, "timed_out");
        assert!(timed_out.report.is_none());
    }

    #[test]
    fn duplicate_or_incomplete_final_payload_is_rejected() {
        let valid = transport_payload(CONTRACT_VERSION).to_string();
        let duplicate = fixture_output(&[run_events(&[valid.clone(), valid])], &[], Some(0), false);
        assert_eq!(duplicate.outcome, "malformed_output");

        let missing_model = run_events(&[json!({
            "contractVersion": CONTRACT_VERSION,
            "effort": "high",
            "documents": documents_payload()["documents"]
        })
        .to_string()]);
        let incomplete = fixture_output(&[missing_model], &[], Some(0), false);
        assert_eq!(incomplete.outcome, "malformed_output");
    }

    #[test]
    fn document_final_payload_requires_one_bounded_unique_documents_envelope() {
        let output = fixture_output(
            &[run_events(&[documents_payload().to_string()])],
            &[],
            Some(0),
            false,
        );
        assert_eq!(output.lifecycle, "completed");
        assert_eq!(output.documents.as_ref().unwrap().len(), 2);
        assert!(output.report.is_none());

        let mut both = documents_payload();
        both["report"] = payload(CONTRACT_VERSION)["report"].clone();
        let output = fixture_output(&[run_events(&[both.to_string()])], &[], Some(0), false);
        assert_eq!(output.outcome, "malformed_output");

        let mut duplicate = documents_payload();
        duplicate["documents"][1]["kind"] = json!("cv");
        let output = fixture_output(&[run_events(&[duplicate.to_string()])], &[], Some(0), false);
        assert_eq!(output.outcome, "malformed_output");
    }

    #[test]
    fn invalid_lifecycle_and_report_schema_are_rejected() {
        let invalid_lifecycle = fixture_output(
            &[step_event("step_finish", "step-finish")],
            &[],
            Some(0),
            false,
        );
        assert_eq!(invalid_lifecycle.outcome, "malformed_output");

        let mut invalid_report = payload(CONTRACT_VERSION);
        invalid_report["report"]["score"] = json!(101);
        let output = fixture_output(
            &[run_events(&[invalid_report.to_string()])],
            &[],
            Some(0),
            false,
        );
        assert_eq!(output.outcome, "malformed_output");
        assert!(output.report.is_none());

        let mut untraceable = payload(CONTRACT_VERSION);
        untraceable["report"]["criteria"][0]["evidence"][0]["source"] = json!("not-selected.md");
        let output = fixture_output(
            &[run_events(&[untraceable.to_string()])],
            &[],
            Some(0),
            false,
        );
        assert_eq!(output.outcome, "malformed_output");

        let mut invalid_url = payload(CONTRACT_VERSION);
        invalid_url["report"]["sources"][0]["url"] = json!("https://");
        let output = fixture_output(
            &[run_events(&[invalid_url.to_string()])],
            &[],
            Some(0),
            false,
        );
        assert_eq!(output.outcome, "malformed_output");
    }

    #[test]
    fn normalized_lifecycle_events_carry_the_versioned_contract() {
        let started = serde_json::to_value(event(RunEventDetail::Started)).unwrap();
        assert_eq!(
            started,
            json!({ "contractVersion": CONTRACT_VERSION, "type": "started" })
        );
        let finished = serde_json::to_value(event(RunEventDetail::Finished {
            lifecycle: "failed",
            outcome: "timed_out",
            exit_code: None,
            resolved_model: None,
            effort: None,
            report: None,
        }))
        .unwrap();
        assert_eq!(finished["contractVersion"], CONTRACT_VERSION);
        assert_eq!(finished["type"], "finished");
        assert_eq!(finished["outcome"], "timed_out");

        let output = serde_json::to_value(failed_output(
            "process_failed",
            Some(1),
            vec![RunDiagnostic {
                stream: "stderr",
                content: b"raw transport".to_vec(),
            }],
        ))
        .unwrap();
        assert!(output.get("diagnostics").is_none());
        assert!(!output.to_string().contains("raw transport"));
    }

    #[tokio::test]
    async fn process_fixture_proves_cwd_environment_exit_spawn_and_timeout_behavior() {
        let temp = tempfile::tempdir().unwrap();
        std::env::set_var("JOBFINDER_ADAPTER_FIXTURE_DIRECTORY", temp.path());
        let executable = std::env::current_exe().unwrap();
        let fixture = Invocation {
            executable: executable.clone(),
            current_directory: temp.path().to_owned(),
            arguments: [
                "--exact",
                "opencode::tests::process_fixture",
                "--ignored",
                "--nocapture",
            ]
            .into_iter()
            .map(Into::into)
            .collect(),
        };
        let result = execute(fixture, None, Some(Duration::from_secs(3)), None, |_| {}).await;
        std::env::remove_var("JOBFINDER_ADAPTER_FIXTURE_DIRECTORY");
        // Version checks and discovery use null stdin, which is not an I/O failure.
        assert!(matches!(
            result,
            ProcessResult::Finished {
                exit_code: Some(0),
                timed_out: false,
                io_failed: false,
                ..
            }
        ));

        let absent = execute(
            Invocation {
                executable: temp.path().join("absent.exe"),
                current_directory: temp.path().to_owned(),
                arguments: Vec::new(),
            },
            None,
            Some(Duration::from_secs(1)),
            None,
            |_| {},
        )
        .await;
        assert!(matches!(absent, ProcessResult::SpawnFailed));

        let sleeping = Invocation {
            executable,
            current_directory: temp.path().to_owned(),
            arguments: [
                "--exact",
                "opencode::tests::sleeping_process_fixture",
                "--ignored",
            ]
            .into_iter()
            .map(Into::into)
            .collect(),
        };
        let started = std::time::Instant::now();
        let result = execute(
            sleeping,
            None,
            Some(Duration::from_millis(100)),
            None,
            |_| {},
        )
        .await;
        assert!(matches!(
            result,
            ProcessResult::Finished {
                timed_out: true,
                ..
            }
        ));
        assert!(started.elapsed() < Duration::from_secs(3));

        let (sender, cancellation) = watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            sender.send_replace(true);
        });
        let cancellable = Invocation {
            executable: std::env::current_exe().unwrap(),
            current_directory: temp.path().to_owned(),
            arguments: [
                "--exact",
                "opencode::tests::sleeping_process_fixture",
                "--ignored",
            ]
            .into_iter()
            .map(Into::into)
            .collect(),
        };
        let result = execute(
            cancellable,
            None,
            Some(Duration::from_secs(3)),
            Some(cancellation),
            |_| {},
        )
        .await;
        assert!(matches!(
            result,
            ProcessResult::Finished {
                cancelled: true,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn late_fixture_can_complete_after_a_cancellation_signal() {
        let (sender, receiver) = watch::channel(false);
        sender.send_replace(true);
        wait_for_cancellation(&mut Some(receiver)).await;
        let output = fake_output("success", "Requested document kinds:\n- cv\n");
        assert_eq!(
            (output.lifecycle, output.outcome),
            ("completed", "completed")
        );
        assert!(output.documents.is_some());
        assert!(output.report.is_none());
    }

    #[test]
    #[ignore = "Subprocess fixture, invoked only by the adapter process test"]
    fn process_fixture() {
        assert_eq!(
            std::env::current_dir().unwrap(),
            Path::new(&std::env::var_os("JOBFINDER_ADAPTER_FIXTURE_DIRECTORY").unwrap())
        );
    }

    #[test]
    #[ignore = "Subprocess fixture, invoked only by the adapter process test"]
    fn sleeping_process_fixture() {
        std::thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn host_aggregation_is_deterministic_and_product_owned() {
        let sources = vec!["career/profile.md".to_string()];
        let report = payload(CONTRACT_VERSION)["report"].clone();
        // The adapter's illustrative 82 is replaced by the computed 100: one
        // meets criterion at weight 100. Score and recommendation come from
        // the host, never the transport.
        assert_eq!(aggregated_score(&report), Some(100));
        let normalized = normalize_accepted_report(&report, &sources).unwrap();
        assert_eq!(normalized["score"], json!(100));
        assert_eq!(normalized["recommendation"], json!("Strong match"));
        // Reordered criteria and narrative wording do not change the score.
        let mut reordered = report.clone();
        reordered["criteria"] = json!([
            {"title": "B", "weight": 50, "status": "partially_meets",
             "rationale": "words do not matter", "evidence": [
                {"kind": "local", "source": "career/profile.md",
                 "excerpt": "x", "url": null}]},
            {"title": "A", "weight": 50, "status": "meets",
             "rationale": "different words", "evidence": [
                {"kind": "local", "source": "career/profile.md",
                 "excerpt": "y", "url": null}]}
        ]);
        let normalized = normalize_accepted_report(&reordered, &sources).unwrap();
        assert_eq!(normalized["score"], json!(75));
        assert_eq!(normalized["recommendation"], json!("Good match"));
        // Unknown and misses contribute nothing; missing Evidence stays unknown.
        let mut unknown = report.clone();
        unknown["criteria"] = json!([
            {"title": "Known", "weight": 100, "status": "unknown",
             "rationale": "No evidence, not negative.", "evidence": []}
        ]);
        let normalized = normalize_accepted_report(&unknown, &sources).unwrap();
        assert_eq!(normalized["score"], json!(0));
        assert_eq!(normalized["recommendation"], json!("Insufficient evidence"));
        // Untraceable Evidence still fails closed.
        let mut untraceable = report.clone();
        untraceable["criteria"][0]["evidence"][0]["source"] = json!("not-selected.md");
        assert!(normalize_accepted_report(&untraceable, &sources).is_none());
    }

    #[test]
    fn protected_characteristic_criteria_fail_closed() {
        let sources = vec!["career/profile.md".to_string()];
        let mut report = payload(CONTRACT_VERSION)["report"].clone();
        report["criteria"][0]["title"] = json!("Age fit");
        assert!(normalize_accepted_report(&report, &sources).is_none());
    }

    #[test]
    fn jev_questions_use_frozen_text_and_ban_protected_inference() {
        let requirements = crate::evaluation::requirements("Rust delivery");
        let batch = crate::evaluation::classification(&requirements);
        let serialized = serde_json::to_string(&batch).unwrap();
        assert!(serialized.contains("Rust delivery"));
        assert!(serialized.contains("protected"));
        assert!(!serialized.contains("snapshot-0.bin"));
    }

    #[test]
    fn documents_prompt_uses_only_frozen_snapshots_and_requests_exact_kinds() {        let source_path = r"C:\career\profile.md";
        let prompt = documents_prompt(
            "posting",
            &json!({
                "score": 100,
                "recommendation": "Strong match",
                "criteria": [{
                    "title": "Rust delivery",
                    "weight": 60,
                    "status": "meets",
                    "rationale": "Built and shipped Rust services.",
                    "qualification": { "statement": "Shipped Rust services", "verdict": "have", "source": "confirmed_by_you" },
                    "evidence": [{ "source": source_path, "excerpt": "must not leak into prompt" }]
                }],
                "strengths": ["Relevant delivery"],
                "gaps": [],
                "uncertainty": [],
                "conflicts": [],
                "actions": []
            }),
            "C:\\work\\jobfinder-frozen-documents-1",
            &[(source_path.into(), "snapshot-0.bin".into())],
            &["cv".into(), "cover_letter".into()],
        );
        assert!(prompt.contains("Use only the frozen files"));
        assert!(prompt.contains("Do not write"));
        assert!(prompt.contains("- cv"));
        assert!(prompt.contains("- cover_letter"));
        assert!(prompt.contains("Do not include report"));
        assert!(!prompt.contains(source_path));
        assert!(prompt.contains("snapshot-0.bin"));
        // Tailored grounding: compact criteria + qualification verdicts travel,
        // raw evidence excerpts and source paths stay out (model reads frozen files).
        assert!(prompt.contains("\"criteria\""));
        assert!(prompt.contains("Rust delivery"));
        assert!(prompt.contains("\"qualification\""));
        assert!(!prompt.contains("\"evidence\""));
        assert!(!prompt.contains("must not leak into prompt"));
        // Agreed tailoring rules are visible to the model.
        assert!(prompt.contains("do not produce a generic CV"));
        assert!(prompt.contains("traceable"));
        assert!(prompt.contains("never invent"));
        assert!(prompt.contains("single-column"));
        assert!(prompt.contains("documents.v2"));
    }

    #[test]
    fn direct_documents_prompt_grounds_without_an_accepted_report() {
        let source_path = r"C:\career\profile.md";
        let prompt = documents_prompt_direct(
            "Junior frontend posting",
            "C:\\work\\jobfinder-frozen-documents-1",
            &[(source_path.into(), "snapshot-0.bin".into())],
            &["cv".into()],
        );
        assert!(prompt.contains("do not produce a generic CV"));
        assert!(prompt.contains("Use only the frozen files"));
        assert!(prompt.contains("Do not write"));
        assert!(prompt.contains("traceable"));
        assert!(prompt.contains("never invent"));
        assert!(prompt.contains("single-column"));
        assert!(prompt.contains("- cv"));
        assert!(prompt.contains("Do not include report"));
        assert!(prompt.contains("snapshot-0.bin"));
        assert!(!prompt.contains(source_path));
        assert!(!prompt.contains("Accepted report"));
        assert!(prompt.contains("Junior frontend posting"));
    }
}
