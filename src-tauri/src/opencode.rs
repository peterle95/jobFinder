use crate::setup::{resolve_opencode_executable, Config, Diagnostic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    ffi::{OsStr, OsString},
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
pub const EVALUATION_PROMPT_VERSION: &str = "evaluation.v1";
pub const INLINE_EVALUATION_PROMPT_VERSION: &str = "evaluation.v2";
pub const DEFAULT_EVALUATION_PROMPT_VERSION: &str = INLINE_EVALUATION_PROMPT_VERSION;
pub const DOCUMENTS_PROMPT_VERSION: &str = "documents.v1";
pub const SUPPORTED_OPENCODE_VERSION: &str = "1.18.31";

pub fn is_evaluation_prompt_version(version: &str) -> bool {
    matches!(
        version,
        EVALUATION_PROMPT_VERSION | INLINE_EVALUATION_PROMPT_VERSION
    )
}
// ponytail: fixed status coefficients; per-criterion model only if thresholds matter.
const SCORE_MEETS: f64 = 1.0;
const SCORE_PARTIALLY: f64 = 0.5;
const PROTECTED_TERMS: &[&str] = &[
    "age",
    "gender",
    "sex",
    "race",
    "ethnicity",
    "ethnic",
    "religion",
    "religious",
    "disability",
    "disabled",
    "sexual orientation",
    "marital",
    "pregnancy",
    "pregnant",
    "national origin",
    "citizenship",
    "genetic",
];
const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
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

fn run_invocation(executable: &Path, working_directory: &Path, model: Option<&str>, variant: Option<&str>) -> Invocation {
    let mut arguments = vec!["run".into(), "--format".into(), "json".into()];
    if let Some(model) = model { arguments.extend(["--model".into(), model.into()]); }
    if let Some(variant) = variant { arguments.extend(["--variant".into(), variant.into()]); }
    Invocation {
        executable: executable.to_owned(),
        current_directory: working_directory.to_owned(),
        arguments,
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
    pub model: Option<String>,
    pub variant: Option<String>,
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
    report: Option<Report>,
    documents: Option<Vec<GeneratedDocumentOutput>>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GeneratedDocumentOutput {
    pub kind: String,
    pub content: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    score: u8,
    recommendation: String,
    criteria: Vec<Criterion>,
    strengths: Vec<String>,
    gaps: Vec<String>,
    uncertainty: Vec<String>,
    conflicts: Vec<String>,
    actions: Vec<String>,
    sources: Vec<ReportSource>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Criterion {
    title: String,
    weight: u8,
    status: CriterionStatus,
    rationale: String,
    evidence: Vec<Evidence>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum CriterionStatus {
    Meets,
    PartiallyMeets,
    Misses,
    Unknown,
    Conflicts,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Evidence {
    kind: EvidenceKind,
    source: String,
    excerpt: Option<String>,
    url: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum EvidenceKind {
    Local,
    External,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReportSource {
    title: String,
    url: String,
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
    source_paths: Vec<String>,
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
        let mut value = match serde_json::from_str::<Value>(text) {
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
        // OpenCode 1.18.31 reports its numeric effort level as a JSON number.
        if value["effort"].is_u64() {
            value["effort"] = Value::String(value["effort"].to_string());
        }
        let Ok(payload) = serde_json::from_value::<FinalPayload>(value) else {
            self.failure.get_or_insert("malformed_output");
            return;
        };
        let valid_result = match (&payload.report, &payload.documents) {
            (Some(report), None) => valid_report(report, &self.source_paths),
            (None, Some(documents)) => valid_documents(documents),
            _ => false,
        };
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

fn valid_report(report: &Report, source_paths: &[String]) -> bool {
    let valid_text = |text: &str, limit: usize| !text.trim().is_empty() && text.len() <= limit;
    let valid_list =
        |items: &[String]| items.len() <= 64 && items.iter().all(|item| valid_text(item, 4096));
    report.score <= 100
        && valid_text(&report.recommendation, 256)
        && !report.criteria.is_empty()
        && report.criteria.len() <= 64
        && report
            .criteria
            .iter()
            .map(|criterion| usize::from(criterion.weight))
            .sum::<usize>()
            == 100
        && report.criteria.iter().all(|criterion| {
            valid_text(&criterion.title, 256)
                && criterion.weight > 0
                && valid_text(&criterion.rationale, 4096)
                && criterion.evidence.len() <= 64
                && (matches!(&criterion.status, CriterionStatus::Unknown)
                    || !criterion.evidence.is_empty())
                && criterion.evidence.iter().all(|evidence| {
                    valid_text(&evidence.source, 32_768)
                        && evidence
                            .excerpt
                            .as_deref()
                            .is_none_or(|excerpt| valid_text(excerpt, 16_384))
                        && evidence
                            .url
                            .as_deref()
                            .is_none_or(|url| valid_url(url) && url.len() <= 4096)
                        && match evidence.kind {
                            EvidenceKind::Local => {
                                evidence.excerpt.is_some()
                                    && evidence.url.is_none()
                                    && source_paths.contains(&evidence.source)
                            }
                            EvidenceKind::External => evidence.url.is_some(),
                        }
                })
        })
        && valid_list(&report.strengths)
        && valid_list(&report.gaps)
        && valid_list(&report.uncertainty)
        && valid_list(&report.conflicts)
        && valid_list(&report.actions)
        && report.sources.len() <= 64
        && report.sources.iter().all(|source| {
            valid_text(&source.title, 512)
                && (valid_url(&source.url) || source_paths.contains(&source.url))
                && source.url.len() <= 4096
        })
}

fn valid_url(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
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

fn executable_with_path(config: Option<&Config>, path: Option<&OsStr>) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "opencode.exe"
    } else {
        "opencode"
    };
    match config {
        Some(config) if !config.opencode_executable.trim().is_empty() => {
            resolve_opencode_executable(&config.opencode_executable).ok()
        }
        _ => path.and_then(|value| {
            std::env::split_paths(value)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(name))
                .find(|path| path.is_file())
        }),
    }
}

fn executable(config: Option<&Config>) -> Option<PathBuf> {
    let path = std::env::var_os("PATH");
    executable_with_path(config, path.as_deref())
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
            } else if std::str::from_utf8(&version).map(str::trim) == Ok(SUPPORTED_OPENCODE_VERSION)
            {
                Ok(diagnostics)
            } else {
                Err(("incompatible_version", diagnostics))
            }
        }
    }
}

pub async fn diagnostic(config: Option<&Config>) -> Diagnostic {
    let Some(executable) = executable(config) else {
        return Diagnostic {
            id: "opencode",
            status: "missing",
            message: if config.is_some_and(|config| !config.opencode_executable.trim().is_empty()) {
                "The saved OpenCode executable was not found. Choose an installed OpenCode 1.18.31 executable and save settings again. Windows requires opencode.exe; .cmd/.bat shell wrappers are not executed."
            } else {
                "OpenCode executable was not found on an absolute PATH entry. Install OpenCode 1.18.31 and restart jobFinder. Windows requires opencode.exe; .cmd/.bat shell wrappers are not executed."
            },
        };
    };
    match compatibility(&executable, None).await {
        Ok(_) => Diagnostic {
            id: "opencode",
            status: "ready",
            message: "OpenCode 1.18.31 matches the pinned one-shot JSON adapter. Model/provider configuration remains external and is inherited when a Run starts.",
        },
        Err(("incompatible_version", _)) => Diagnostic {
            id: "opencode",
            status: "invalid",
            message: "OpenCode is installed but its version is unsupported. Install OpenCode 1.18.31 and retry; jobFinder fails closed on other CLI contracts.",
        },
        Err(("process_failed", _)) => Diagnostic {
            id: "opencode",
            status: "invalid",
            message: "OpenCode --version exited unsuccessfully. Repair or install OpenCode 1.18.31 and retry. Output is withheld.",
        },
        Err(_) => Diagnostic {
            id: "opencode",
            status: "unavailable",
            message: "OpenCode could not complete the bounded compatibility check. Check executable permissions, install OpenCode 1.18.31, and retry.",
        },
    }
}

/// Fixed versioned prompt for the first Evaluation path. The model must read
/// only the frozen copies under `frozen_dir`, cite the original `sources`
/// identities in Evidence, mark missing Evidence as unknown, sum Criterion
/// weights to 100, and never score protected characteristics.
pub fn evaluation_prompt(
    version: &str,
    posting: &str,
    frozen_dir: &str,
    sources: &[(String, String)],
    snapshots: &[crate::storage::Snapshot],
) -> Option<String> {
    match version {
        EVALUATION_PROMPT_VERSION => Some(evaluation_prompt_v1(posting, frozen_dir, sources)),
        INLINE_EVALUATION_PROMPT_VERSION => Some(evaluation_prompt_v2(posting, sources, snapshots)),
        _ => None,
    }
}

pub fn inline_evaluation_prompt_fits(
    posting: &str,
    sources: &[(String, String)],
    contents: &[&[u8]],
) -> bool {
    if contents
        .iter()
        .any(|content| std::str::from_utf8(content).is_err())
    {
        return false;
    }
    let snapshots = contents
        .iter()
        .zip(sources)
        .enumerate()
        .map(
            |(position, (content, (source_path, _)))| crate::storage::Snapshot {
                position: position as i32,
                source_path: source_path.clone(),
                content: content.to_vec(),
                byte_length: i64::try_from(content.len()).unwrap_or(i64::MAX),
                modified_unix_ms: None,
            },
        )
        .collect::<Vec<_>>();
    evaluation_prompt_v2(posting, sources, &snapshots).len() <= MAX_PROMPT_BYTES
}

fn evaluation_prompt_v1(posting: &str, frozen_dir: &str, sources: &[(String, String)]) -> String {
    let mut prompt = String::from(
        "Evaluate the job posting against the frozen career-material copies. Read only the frozen files; do not read live source paths. List the frozen directory exactly once, then read each listed snapshot exactly once in full. Do not probe interpreters, inspect encodings, partially read files, or re-read snapshots. Negative examples: `python3 --version` failed because Python was not found; `Get-Content -TotalCount 200` followed by a full `Get-Content` wasted a snapshot re-read. Cite original source identities in local Evidence. Mark missing Evidence as unknown, never as negative. Use weighted Criteria totaling 100. Do not consider age, gender, sex, race, ethnicity, religion, disability, sexual orientation, marital status, pregnancy, national origin, citizenship, or genetic information in any Criterion, weight, score, or recommendation. Emit exactly one final JSON payload with contractVersion jobfinder.run.v1, resolvedModel, effort, and report { score, recommendation, criteria [{ title, weight, status (meets|partially_meets|misses|unknown|conflicts), rationale, evidence [{ kind (local|external), source, excerpt?, url? }] }], strengths, gaps, uncertainty, conflicts, actions, sources [{ title, url }] }. Report sources are external http/https links only; use an empty array when there are none.\n",
    );
    prompt.push_str("Posting:\n");
    prompt.push_str(posting);
    prompt.push_str("\nFrozen directory:\n");
    prompt.push_str(frozen_dir);
    prompt.push_str("\nSources (original identity -> frozen relative path):\n");
    for (original, frozen) in sources {
        prompt.push_str(original);
        prompt.push_str(" -> ");
        prompt.push_str(frozen);
        prompt.push('\n');
    }
    prompt
}

fn evaluation_prompt_v2(
    posting: &str,
    sources: &[(String, String)],
    snapshots: &[crate::storage::Snapshot],
) -> String {
    let mut prompt = String::from(
        "Evaluate the job posting against the inline frozen career-material snapshots below. Make zero tool calls. Cite original source identities in local Evidence. Mark missing Evidence as unknown, never as negative. Use weighted Criteria totaling 100. Do not consider age, gender, sex, race, ethnicity, religion, disability, sexual orientation, marital status, pregnancy, national origin, citizenship, or genetic information in any Criterion, weight, score, or recommendation. Emit exactly one final JSON payload with contractVersion jobfinder.run.v1, resolvedModel, effort, and report { score, recommendation, criteria [{ title, weight, status (meets|partially_meets|misses|unknown|conflicts), rationale, evidence [{ kind (local|external), source, excerpt?, url? }] }], strengths, gaps, uncertainty, conflicts, actions, sources [{ title, url }] }. Report sources are external http/https links only; use an empty array when there are none.\nPosting:\n",
    );
    prompt.push_str(posting);
    prompt.push_str("\nFrozen snapshots (original identity -> content):\n");
    for ((original, _), snapshot) in sources.iter().zip(snapshots) {
        prompt.push_str(original);
        prompt.push_str("\n---\n");
        prompt.push_str(&String::from_utf8_lossy(&snapshot.content));
        prompt.push_str("\n---\n");
    }
    prompt
}

/// Fixed prompt for Generated Documents. It passes a compact accepted-report
/// summary and frozen relative filenames; OpenCode must read only the
/// temporary frozen files and return Markdown in the document envelope.
pub fn documents_prompt(
    posting: &str,
    accepted_report: &Value,
    frozen_dir: &str,
    sources: &[(String, String)],
    kinds: &[String],
) -> String {
    let accepted_report = serde_json::json!({
        "score": accepted_report.get("score"),
        "recommendation": accepted_report.get("recommendation"),
        "strengths": accepted_report.get("strengths"),
        "gaps": accepted_report.get("gaps"),
        "uncertainty": accepted_report.get("uncertainty"),
        "conflicts": accepted_report.get("conflicts"),
        "actions": accepted_report.get("actions"),
    });
    let mut prompt = String::from(
        "Generate application documents from the accepted Evaluation. Use only the frozen files listed below; they are read-only. Do not write, edit, rename, or create any files. Return Markdown only in exactly one final JSON payload with contractVersion jobfinder.run.v1, resolvedModel, effort, and documents [{ kind (cv|cover_letter), content }]. Do not include report. Return exactly the requested kinds once each.\nPosting:\n",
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

/// Deterministic host-side aggregation: meets=1, partially_meets=0.5, all
/// other statuses contribute 0. Score is round(sum(weight * coefficient)).
pub fn aggregated_score(report: &Value) -> Option<u8> {
    let criteria = report.get("criteria")?.as_array()?;
    let mut total = 0.0;
    for criterion in criteria {
        let weight = criterion.get("weight")?.as_u64()? as f64;
        let coefficient = match criterion.get("status")?.as_str()? {
            "meets" => SCORE_MEETS,
            "partially_meets" => SCORE_PARTIALLY,
            _ => 0.0,
        };
        total += weight * coefficient;
    }
    let rounded = total.round();
    if !(0.0..=100.0).contains(&rounded) {
        return None;
    }
    Some(rounded as u8)
}

fn has_protected_characteristic(report: &Report) -> bool {
    report.criteria.iter().any(|criterion| {
        let title = criterion.title.to_lowercase();
        let words = title
            .split(|character: char| !character.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>();
        PROTECTED_TERMS.iter().any(|term| {
            let term = term.split_whitespace().collect::<Vec<_>>();
            words.windows(term.len()).any(|words| words == term)
        })
    })
}

/// Product-owned recommendation thresholds. The host derives the persisted
/// recommendation from the aggregated score; the adapter's wording is kept
/// only for schema compatibility.
pub fn recommendation_for(score: u8) -> &'static str {
    match score {
        80..=100 => "Strong match",
        60..=79 => "Good match",
        40..=59 => "Partial match",
        20..=39 => "Weak match",
        _ => "Insufficient evidence",
    }
}

/// Host-side acceptance: schema-valid, provenance-bound, and free of
/// protected-characteristic Criteria. The persisted score and recommendation
/// are recomputed here, never trusted from the adapter. Fail closed.
pub fn normalize_accepted_report(report: &Value, source_paths: &[String]) -> Option<Value> {
    let parsed = serde_json::from_value::<Report>(report.clone()).ok()?;
    if !valid_report(&parsed, source_paths) || has_protected_characteristic(&parsed) {
        return None;
    }
    let score = aggregated_score(report)?;
    let mut normalized = report.clone();
    normalized["score"] = score.into();
    normalized["recommendation"] = recommendation_for(score).into();
    normalized["sources"]
        .as_array_mut()?
        .retain(|source| source["url"].as_str().is_some_and(valid_url));
    Some(normalized)
}

fn fake_report(source_paths: &[String]) -> Value {
    if source_paths.is_empty() {
        serde_json::json!({
            "score": 0,
            "recommendation": "Insufficient evidence",
            "criteria": [{
                "title": "Available evidence",
                "weight": 100,
                "status": "unknown",
                "rationale": "No sources were selected, so fit is unknown rather than negative.",
                "evidence": []
            }],
            "strengths": [],
            "gaps": [],
            "uncertainty": ["No career materials were provided."],
            "conflicts": [],
            "actions": ["Select career materials and retry."],
            "sources": []
        })
    } else {
        serde_json::json!({
            "score": 100,
            "recommendation": "Strong match",
            "criteria": [{
                "title": "Relevant experience",
                "weight": 100,
                "status": "meets",
                "rationale": "The frozen source supports the requirement.",
                "evidence": [{
                    "kind": "local",
                    "source": source_paths[0],
                    "excerpt": "Frozen excerpt.",
                    "url": null
                }]
            }],
            "strengths": ["Relevant experience"],
            "gaps": [],
            "uncertainty": [],
            "conflicts": [],
            "actions": ["Confirm scope in interview"],
            "sources": []
        })
    }
}

fn fake_output(source_paths: &[String], mode: &str, prompt: &str) -> RunOutput {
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
        None
    };
    RunOutput {
        contract_version: CONTRACT_VERSION,
        lifecycle: "completed",
        outcome: "completed",
        exit_code: Some(0),
        resolved_model: Some("fake-model".into()),
        effort: Some("low".into()),
        report: documents.is_none().then(|| fake_report(source_paths)),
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
        request.model.as_deref(),
        request.variant.as_deref(),
        publish,
    )
    .await
}

/// Orchestrated Evaluation path: sources are already frozen snapshots, so
/// filesystem re-authorization is skipped. Identities are used only for
/// Evidence provenance validation. Prompt/timeout validation is shared.
pub async fn run_trusted<F>(
    config: &Config,
    prompt: &str,
    timeout_ms: Option<u64>,
    model: Option<&str>,
    variant: Option<&str>,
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
        || model.is_some_and(|value| value.trim().is_empty() || value.len() > 256)
        || variant.is_some_and(|value| value.trim().is_empty() || value.len() > 256)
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
        model,
        variant,
        publish,
    )
    .await
}

async fn run_inner<F>(
    config: &Config,
    prompt: &str,
    timeout: Option<Duration>,
    source_paths: Vec<String>,
    mut cancellation: Option<watch::Receiver<bool>>,
    model: Option<&str>,
    variant: Option<&str>,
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
            let output = fake_output(&source_paths, &mode, prompt);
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
            let output = fake_output(&source_paths, "success", prompt);
            publish(finished_event(&output));
            return Ok(output);
        }
    }
    let Some(executable) = executable(Some(config)) else {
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
    let mut state = ContractState {
        source_paths,
        ..Default::default()
    };
    let process = execute(
        run_invocation(&executable, Path::new(&config.working_directory), model, variant),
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
    event(RunEventDetail::Finished {
        lifecycle: output.lifecycle,
        outcome: output.outcome,
        exit_code: output.exit_code,
        resolved_model: output.resolved_model.clone(),
        effort: output.effort.clone(),
        report: output.report.clone(),
    })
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
    let (resolved_model, effort, report, documents) = match payload {
        Some(payload) => (
            Some(payload.resolved_model),
            Some(payload.effort),
            payload
                .report
                .map(|report| serde_json::to_value(report).unwrap()),
            payload.documents,
        ),
        None => (None, None, None, None),
    };
    RunOutput {
        contract_version: CONTRACT_VERSION,
        lifecycle,
        outcome,
        exit_code,
        resolved_model,
        effort,
        report,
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
        let mut state = ContractState {
            source_paths: vec!["career/profile.md".into()],
            ..Default::default()
        };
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

    #[test]
    fn invocation_is_pinned_uses_the_saved_directory_and_keeps_prompt_off_arguments() {
        let invocation = run_invocation(Path::new(r"C:\bin\opencode.exe"), Path::new(r"C:\work"), None, None);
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

    #[test]
    fn saved_executable_is_selected_without_path_lookup() {
        let temp = tempfile::tempdir().unwrap();
        let configured_path = temp.path().join(if cfg!(windows) {
            "opencode.exe"
        } else {
            "opencode"
        });
        std::fs::write(&configured_path, b"fixture").unwrap();
        let config = Config {
            repository: String::new(),
            working_directory: String::new(),
            opencode_executable: configured_path.to_string_lossy().into_owned(),
            career_material_paths: Vec::new(),
            db_host: String::new(),
            db_port: 0,
            db_name: String::new(),
            db_user: String::new(),
            password_env: String::new(),
        };
        assert_eq!(
            executable(Some(&config)),
            Some(configured_path.canonicalize().unwrap())
        );
    }

    #[test]
    fn blank_settings_use_path_but_missing_configured_paths_do_not() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join(if cfg!(windows) {
            "opencode.exe"
        } else {
            "opencode"
        });
        std::fs::write(&executable, b"fixture").unwrap();
        let blank = Config {
            repository: String::new(),
            working_directory: String::new(),
            opencode_executable: String::new(),
            career_material_paths: Vec::new(),
            db_host: String::new(),
            db_port: 0,
            db_name: String::new(),
            db_user: String::new(),
            password_env: String::new(),
        };
        let mut missing = blank.clone();
        missing.opencode_executable = temp
            .path()
            .join("missing")
            .join(if cfg!(windows) {
                "opencode.exe"
            } else {
                "opencode"
            })
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            executable_with_path(Some(&blank), Some(temp.path().as_os_str())),
            Some(executable)
        );
        assert_eq!(
            executable_with_path(Some(&missing), Some(temp.path().as_os_str())),
            None
        );
    }

    #[test]
    fn supported_fixture_produces_only_a_validated_completed_contract() {
        let stream = run_events(&[
            "I will prepare the report without exposing raw transport.".into(),
            payload(CONTRACT_VERSION).to_string(),
        ]);
        let split = vec![stream[..17].to_vec(), stream[17..].to_vec()];
        let output = fixture_output(&split, &[vec![0, 255]], Some(0), false);

        assert_eq!(output.lifecycle, "completed");
        assert_eq!(output.outcome, "completed");
        assert_eq!(output.resolved_model.as_deref(), Some("provider/model"));
        assert_eq!(output.effort.as_deref(), Some("high"));
        assert_eq!(output.report.as_ref().unwrap()["score"], 82);
        assert_eq!(output.diagnostics.len(), 3);
        assert_eq!(output.diagnostics[2].content, vec![0, 255]);
    }

    #[test]
    fn numeric_effort_from_opencode_is_retained_as_text() {
        let mut numeric_effort = payload(CONTRACT_VERSION);
        numeric_effort["effort"] = json!(1);
        let output = fixture_output(
            &[run_events(&[numeric_effort.to_string()])],
            &[],
            Some(0),
            false,
        );

        assert_eq!(output.lifecycle, "completed");
        assert_eq!(output.effort.as_deref(), Some("1"));
    }

    #[test]
    fn authorized_local_report_sources_are_accepted_but_not_linked() {
        let mut local_source = payload(CONTRACT_VERSION);
        local_source["report"]["sources"][0]["url"] = json!("career/profile.md");
        let output = fixture_output(
            &[run_events(&[local_source.to_string()])],
            &[],
            Some(0),
            false,
        );

        assert_eq!(output.lifecycle, "completed");
        let normalized = normalize_accepted_report(
            output.report.as_ref().unwrap(),
            &["career/profile.md".into()],
        )
        .unwrap();
        assert_eq!(normalized["sources"], json!([]));
    }

    #[test]
    fn malformed_unsupported_incomplete_exit_and_timeout_results_fail_closed() {
        let malformed = fixture_output(&[b"{broken\n".to_vec()], &[], Some(0), false);
        assert_eq!(
            (malformed.lifecycle, malformed.outcome),
            ("failed", "malformed_output")
        );

        let unsupported = fixture_output(
            &[run_events(&[payload("jobfinder.run.v2").to_string()])],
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

        let valid = run_events(&[payload(CONTRACT_VERSION).to_string()]);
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
        let valid = payload(CONTRACT_VERSION).to_string();
        let duplicate = fixture_output(&[run_events(&[valid.clone(), valid])], &[], Some(0), false);
        assert_eq!(duplicate.outcome, "malformed_output");

        let missing_model = run_events(&[json!({
            "contractVersion": CONTRACT_VERSION,
            "effort": "high",
            "report": payload(CONTRACT_VERSION)["report"]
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
        assert!(matches!(
            result,
            ProcessResult::Finished {
                exit_code: Some(0),
                timed_out: false,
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
        std::env::set_var("JOBFINDER_FAKE_OPENCODE", "late");
        let output = run_trusted(
            &Config {
                repository: "C:\\sources".into(),
                working_directory: "C:\\working".into(),
                opencode_executable: crate::setup::default_opencode_executable(),
                career_material_paths: Vec::new(),
                db_host: "127.0.0.1".into(),
                db_port: 5432,
                db_name: "test".into(),
                db_user: "test".into(),
                password_env: String::new(),
            },
            "prompt",
            None,
            None,
            None,
            vec!["career/profile.md".into()],
            Some(receiver),
            |_| {},
        )
        .await
        .unwrap();
        std::env::remove_var("JOBFINDER_FAKE_OPENCODE");
        assert_eq!(
            (output.lifecycle, output.outcome),
            ("completed", "completed")
        );
        assert!(output.report.is_some());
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

        report["criteria"][0]["title"] = json!("Sexual-orientation requirement");
        assert!(normalize_accepted_report(&report, &sources).is_none());

        report["criteria"][0]["title"] = json!("AI agent layer and modern AI toolkit");
        assert!(normalize_accepted_report(&report, &sources).is_some());
    }

    #[test]
    fn evaluation_prompt_prescribes_single_pass_frozen_snapshot_reads() {
        let prompt = evaluation_prompt(
            EVALUATION_PROMPT_VERSION,
            "posting",
            "C:\\work\\jobfinder-frozen-1",
            &[("career/profile.md".into(), "snapshot-0.txt".into())],
            &[],
        )
        .unwrap();
        assert!(prompt.contains("posting"));
        assert!(prompt.contains("career/profile.md"));
        assert!(prompt.contains("snapshot-0.txt"));
        assert!(prompt.contains("List the frozen directory exactly once"));
        assert!(prompt.contains("read each listed snapshot exactly once in full"));
        assert!(prompt.contains("Do not probe interpreters"));
        assert!(prompt.contains("Do not probe interpreters, inspect encodings, partially read files, or re-read snapshots"));
        assert!(prompt.contains("`python3 --version` failed because Python was not found"));
        assert!(prompt.contains("`Get-Content -TotalCount 200` followed by a full `Get-Content` wasted a snapshot re-read"));
        assert!(prompt.contains("unknown"));
        assert!(prompt.contains("protected") || prompt.contains("Do not consider"));
    }

    #[test]
    fn inline_evaluation_prompt_embeds_snapshots_and_forbids_tools() {
        let snapshots = vec![crate::storage::Snapshot {
            position: 0,
            source_path: "career/profile.md".into(),
            content: b"Built jobFinder.".to_vec(),
            byte_length: 16,
            modified_unix_ms: None,
        }];
        let prompt = evaluation_prompt(
            INLINE_EVALUATION_PROMPT_VERSION,
            "posting",
            "unused",
            &[("career/profile.md".into(), "snapshot-0.txt".into())],
            &snapshots,
        )
        .unwrap();
        assert!(prompt.contains("Make zero tool calls"));
        assert!(prompt.contains("career/profile.md"));
        assert!(prompt.contains("Built jobFinder."));
        assert!(evaluation_prompt("evaluation.v3", "", "", &[], &[]).is_none());
    }

    #[test]
    fn documents_prompt_uses_only_frozen_snapshots_and_requests_exact_kinds() {
        let source_path = r"C:\career\profile.md";
        let prompt = documents_prompt(
            "posting",
            &json!({
                "score": 100,
                "recommendation": "Strong match",
                "criteria": [{ "evidence": [{ "source": source_path }] }],
                "strengths": ["Relevant delivery"],
                "gaps": [],
                "uncertainty": [],
                "conflicts": [],
                "actions": []
            }),
            "C:\\work\\jobfinder-frozen-documents-1",
            &[(source_path.into(), "snapshot-0.txt".into())],
            &["cv".into(), "cover_letter".into()],
        );
        assert!(prompt.contains("Use only the frozen files"));
        assert!(prompt.contains("Do not write"));
        assert!(prompt.contains("- cv"));
        assert!(prompt.contains("- cover_letter"));
        assert!(prompt.contains("Do not include report"));
        assert!(!prompt.contains(source_path));
        assert!(prompt.contains("snapshot-0.txt"));
        assert!(!prompt.contains("\"criteria\""));
        assert!(!prompt.contains("\"source\""));
    }
}
