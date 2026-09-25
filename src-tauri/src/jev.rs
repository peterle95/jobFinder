use crate::{
    evaluation,
    opencode::{RunDiagnostic, RunEvent, RunEventDetail, RunOutput},
    setup::Diagnostic,
    storage::Snapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::watch;

const ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
// ponytail: 47-question batches succeed, 150+ fail; split instead of tuning the server.
const MAX_QUESTIONS_PER_REQUEST: usize = 50;

#[derive(Clone, Serialize)]
pub struct Batch {
    pub state: Value,
    pub model: String,
    pub questions: BTreeMap<String, Question>,
}

#[derive(Clone, Serialize)]
pub struct Question {
    #[serde(rename = "type")]
    pub kind: String,
    pub instructions: Value,
    pub criteria: BTreeMap<String, Value>,
}

impl Question {
    pub fn new(instructions: Value, options: &[(&str, &str)]) -> Self {
        Self {
            kind: "choice".into(),
            instructions,
            criteria: options
                .iter()
                .map(|(key, desc)| (key.to_string(), json!(desc)))
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Answer {
    #[serde(rename = "type")]
    pub kind: String,
    pub choice: String,
    pub probabilities: BTreeMap<String, f64>,
    pub confidence: f64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Response {
    pub model: String,
    pub answers: BTreeMap<String, Answer>,
    pub usage: BTreeMap<String, u64>,
}

pub fn validate(bytes: &[u8], batch: &Batch) -> Result<Response, &'static str> {
    let response: Response = serde_json::from_slice(bytes).map_err(|_| "malformed_output")?;
    if response.model.trim().is_empty()
        || response.model.len() > 256
        || !response
            .model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._/".contains(&c))
        || response.answers.len() != batch.questions.len()
    {
        return Err("malformed_output");
    }
    for (id, question) in &batch.questions {
        let answer = response.answers.get(id).ok_or("incomplete_output")?;
        if answer.kind != "choice"
            || !question.criteria.contains_key(&answer.choice)
            || !answer.confidence.is_finite()
            || !(0.0..=1.0).contains(&answer.confidence)
            || answer.probabilities.len() != question.criteria.len()
            || !question
                .criteria
                .keys()
                .all(|key| answer.probabilities.contains_key(key))
            || answer
                .probabilities
                .values()
                .any(|p| !p.is_finite() || !(0.0..=1.0).contains(p))
            // ponytail: 2-decimal rounding can drift sum by ~0.01; scoring uses choice/confidence only.
            || (answer.probabilities.values().sum::<f64>() - 1.0).abs() > 0.011
            || answer
                .probabilities
                .values()
                .any(|p| *p > answer.probabilities[&answer.choice] + 0.000001)
        {
            return Err("malformed_output");
        }
    }
    Ok(response)
}

async fn request(
    client: &reqwest::Client,
    endpoint: &str,
    key: &str,
    batch: &Batch,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    let body = serde_json::to_vec(batch).map_err(|_| ("invalid", None))?;
    // Bounded serialized payload, including repeated per-question retrieval.
    if body.len() > 2 * 1024 * 1024 {
        return Err(("request_overflow", None));
    }
    for attempt in 0..=3u32 {
        let mut response = client
            .post(endpoint)
            .bearer_auth(key)
            .header("Content-Type", "application/json")
            .body(body.clone())
            .send()
            .await
            .map_err(|_| ("unavailable", None))?;
        match response.status().as_u16() {
            401 => return Err(("invalid_key", None)),
            422 => return Err(("invalid_request", None)),
            429 | 529 if attempt < 3 => {
                let jitter = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .subsec_millis()
                    % 200;
                drop(response);
                tokio::time::sleep(Duration::from_millis(
                    250 * (1u64 << attempt) + u64::from(jitter),
                ))
                .await;
                continue;
            }
            200 => {}
            _ => return Err(("unavailable", None)),
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(("response_overflow", None));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| ("unavailable", None))?
        {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(("response_overflow", None));
            }
            bytes.extend_from_slice(&chunk);
        }
        let response =
            validate(&bytes, batch).map_err(|reason| (reason, Some(bytes)))?;
        if !key.is_empty() && response.model.contains(key) {
            let raw = serde_json::to_vec(&response).unwrap_or_default();
            return Err(("malformed_output", Some(raw)));
        }
        return Ok(response);
    }
    Err(("unavailable", None))
}

fn client() -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "unavailable")
}

fn fake(batch: &Batch, mode: &str) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    match mode {
        "failure" | "rate_limit" => return Err(("unavailable", None)),
        "malformed" => return Err(("malformed_output", None)),
        "incomplete" => return Err(("incomplete_output", None)),
        "success" | "low_confidence" | "classification_mix" | "semantic_memory" => {}
        _ => return Err(("invalid_fake_mode", None)),
    }
    let answers: BTreeMap<_, _> = batch
        .questions
        .iter()
        .map(|(id, q)| {
            let choice = if q.criteria.contains_key("must_have") {
                if mode == "classification_mix" {
                    match id.as_str() {
                        "r0" => "responsibility", "r2" => "nice_to_have",
                        "r3" => "context", "r4" => "not_requirement", _ => "must_have",
                    }
                } else { "must_have" }.to_owned()
            } else if q.criteria.contains_key("meets") {
                if mode == "classification_mix" { "unknown" } else { "meets" }.to_owned()
            } else if q.criteria.contains_key("explicit") {
                "unknown".into()
            } else if q.criteria.contains_key("applies") {
                if mode == "semantic_memory" { "applies" } else { "unknown" }.into()
            } else {
                q.criteria
                    .keys()
                    .find(|key| key.as_str() != "none")
                    .cloned()
                    .unwrap_or("none".into())
            };
            (
                id.clone(),
                Answer {
                    kind: "choice".into(),
                    probabilities: q
                        .criteria
                        .keys()
                        .map(|k| (k.clone(), if k == &choice { 1.0 } else { 0.0 }))
                        .collect(),
                    choice,
                    confidence: if mode == "low_confidence" { 0.5 } else { 1.0 },
                },
            )
        })
        .collect();
    validate(
        &serde_json::to_vec(&Response {
            model: "fake-jev".into(),
            answers,
            usage: BTreeMap::new(),
        })
        .unwrap(),
        batch,
    )
    .map_err(|reason| (reason, None))
}

async fn decide(
    client: &reqwest::Client,
    key: &str,
    batch: &Batch,
    mode: Option<&str>,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    match mode {
        Some(mode) => fake(batch, mode),
        None => request(client, ENDPOINT, key, batch).await,
    }
}

async fn decide_batched(
    client: &reqwest::Client,
    key: &str,
    batch: &Batch,
    mode: Option<&str>,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    if batch.questions.len() <= MAX_QUESTIONS_PER_REQUEST {
        return decide(client, key, batch, mode).await;
    }
    let ids: Vec<String> = batch.questions.keys().cloned().collect();
    let mut answers = BTreeMap::new();
    let mut usage: BTreeMap<String, u64> = BTreeMap::new();
    let mut model: Option<String> = None;
    for chunk in ids.chunks(MAX_QUESTIONS_PER_REQUEST) {
        let questions = chunk
            .iter()
            .map(|id| (id.clone(), batch.questions[id].clone()))
            .collect();
        let sub = Batch {
            state: batch.state.clone(),
            model: batch.model.clone(),
            questions,
        };
        let response = decide(client, key, &sub, mode).await?;
        model.get_or_insert(response.model);
        answers.extend(response.answers);
        for (k, v) in response.usage {
            *usage.entry(k).or_insert(0) += v;
        }
    }
    Ok(Response {
        model: model.unwrap_or_else(|| "jev-1.13.0".into()),
        answers,
        usage,
    })
}

fn event(detail: RunEventDetail) -> RunEvent {
    RunEvent {
        contract_version: evaluation::CONTRACT_VERSION,
        detail,
    }
}

pub fn output(outcome: &'static str) -> RunOutput {
    RunOutput {
        contract_version: evaluation::CONTRACT_VERSION,
        lifecycle: match outcome {
            "completed" => "completed",
            "cancelled" => "cancelled",
            "incomplete_output" => "incomplete",
            _ => "failed",
        },
        outcome,
        exit_code: None,
        resolved_model: None,
        effort: Some("structured-decision".into()),
        report: None,
        documents: None,
        diagnostics: Vec::new(),
    }
}

async fn cancelled(cancellation: &mut watch::Receiver<bool>) {
    loop {
        if *cancellation.borrow_and_update() {
            return;
        }
        if cancellation.changed().await.is_err() {
            return;
        }
    }
}

pub async fn evaluate<F>(
    posting: &str,
    snapshots: &[Snapshot],
    version: evaluation::Version,
    remembered: &BTreeMap<String, crate::storage::QualificationVerdict>,
    timeout_ms: Option<u64>,
    cancellation: watch::Receiver<bool>,
    publish: F,
) -> RunOutput
where
    F: FnMut(RunEvent),
{
    evaluate_with_mode(
        posting,
        snapshots,
        version,
        remembered,
        timeout_ms,
        cancellation,
        publish,
        std::env::var("JOBFINDER_FAKE_JEV").ok(),
    )
    .await
}

async fn evaluate_with_mode<F>(
    posting: &str,
    snapshots: &[Snapshot],
    version: evaluation::Version,
    remembered: &BTreeMap<String, crate::storage::QualificationVerdict>,
    timeout_ms: Option<u64>,
    mut cancellation: watch::Receiver<bool>,
    mut publish: F,
    mode: Option<String>,
) -> RunOutput
where
    F: FnMut(RunEvent),
{
    publish(event(RunEventDetail::Started));
    let mut diagnostics = Vec::new();
    let work = async {
        let mut requirements = if version == evaluation::Version::V2 {
            let (requirements, filter) = evaluation::filter::prepare(posting);
            diagnostics.push(RunDiagnostic {
                stream: "requirement_filter",
                content: serde_json::to_vec(&filter).unwrap(),
            });
            publish(event(RunEventDetail::RequirementsFiltered { filter }));
            requirements
        } else {
            evaluation::requirements(posting)
        };
        let key = if mode.is_some() {
            String::new()
        } else {
            crate::secrets::jev().map_err(|_| "unavailable")?
                .filter(|key| !key.trim().is_empty())
                .ok_or("missing_key")?
        };
        let client = client()?;
        let (chunks, unsupported) = evaluation::chunks(snapshots);
        let mut classes = BTreeMap::new();
        let mut matches = BTreeMap::new();
        let mut model = "not_called".to_string();
        if !requirements.is_empty() {
            let response = match decide_batched(
                &client,
                &key,
                &evaluation::classification(&requirements),
                mode.as_deref(),
            )
            .await
            {
                Ok(response) => response,
                Err((reason, raw)) => {
                    if let Some(bytes) = raw {
                        diagnostics.push(RunDiagnostic {
                            stream: "jev",
                            content: bytes,
                        });
                    }
                    return Err(reason);
                }
            };
            diagnostics.push(RunDiagnostic {
                stream: "jev",
                content: serde_json::to_vec(&response).unwrap(),
            });
            model = response.model;
            classes = response.answers;
            if version == evaluation::Version::V2 {
                // The same subset reaches matching, weights, reports, and remembered qualifications.
                requirements.retain(|r| matches!(classes[&r.id].choice.as_str(), "must_have" | "nice_to_have"));
            }
            publish(event(RunEventDetail::Activity {
                timestamp: 0,
                activity: "classified",
            }));
            let batch = evaluation::matching(&requirements, &classes, &chunks, remembered);
            if !batch.questions.is_empty() {
                let response = match decide_batched(&client, &key, &batch, mode.as_deref()).await
                {
                    Ok(response) => response,
                    Err((reason, raw)) => {
                        if let Some(bytes) = raw {
                            diagnostics.push(RunDiagnostic {
                                stream: "jev",
                                content: bytes,
                            });
                        }
                        return Err(reason);
                    }
                };
                diagnostics.push(RunDiagnostic {
                    stream: "jev",
                    content: serde_json::to_vec(&response).unwrap(),
                });
                model = response.model;
                matches = response.answers;
                publish(event(RunEventDetail::Activity {
                    timestamp: 0,
                    activity: "matched",
                }));
            }
        }
        let report =
            evaluation::build_report_with_qualifications(&requirements, &chunks, &classes, &matches, unsupported, remembered, &BTreeMap::new())
                .ok_or("rejected_output")?;
        let mut result = output("completed");
        result.resolved_model = Some(model);
        result.report = Some(report);
        Ok::<_, &'static str>(result)
    };
    let mut result = tokio::select! {
        biased;
        _ = cancelled(&mut cancellation) => output("cancelled"),
        result = tokio::time::timeout(Duration::from_millis(timeout_ms.unwrap_or(240_000)), work) => match result {
            Ok(Ok(output)) => output,
            Ok(Err(reason)) => output(reason),
            Err(_) => output("timed_out"),
        }
    };
    result.diagnostics = diagnostics;
    result
}

pub async fn diagnostic() -> Diagnostic {
    let key = match crate::secrets::jev() {
        Ok(Some(key)) if !key.trim().is_empty() => key,
        Ok(_) => return Diagnostic { id: "jev", status: "missing", message: "Enter your Jev API key in setup. It is saved in the OS credential manager; OpenCode is optional for documents." },
        Err(()) => return Diagnostic { id: "jev", status: "unavailable", message: "Unlock the OS credential manager and retry the Jev check." },
    };
    let batch = Batch {
        state: json!("connection check"),
        model: "jev-latest".into(),
        questions: BTreeMap::from([(
            "check".into(),
            Question::new(json!("Choose ready."), &[("ready", "Connection check")]),
        )]),
    };
    let result = match client() {
        Ok(client) => request(&client, ENDPOINT, &key, &batch).await,
        Err(e) => Err((e, None)),
    };
    match result {
        Ok(_) => Diagnostic { id: "jev", status: "ready", message: "Jev authenticated successfully. Evaluation sends selected career text to TypeSafe; OpenCode is needed only for documents." },
        Err(("invalid_key", _)) => Diagnostic { id: "jev", status: "invalid", message: "Jev rejected the saved key. Replace it in setup; the key and server response are withheld." },
        Err(("invalid_request" | "malformed_output" | "incomplete_output", _)) => Diagnostic { id: "jev", status: "invalid", message: "Jev returned an incompatible structured contract. Check the supported API contract before retrying." },
        Err(_) => Diagnostic { id: "jev", status: "unavailable", message: "Jev is unavailable or its bounded check failed. Check connectivity and retry after rate limits or service recovery." },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn batch() -> Batch {
        Batch {
            state: json!("Rust"),
            model: "jev-latest".into(),
            questions: BTreeMap::from([(
                "r0".into(),
                Question::new(
                    json!("Match?"),
                    &[("meets", "Evidence"), ("unknown", "No evidence")],
                ),
            )]),
        }
    }

    fn response() -> Value {
        json!({"model": "jev-1.13.0", "answers": {"r0": {"type": "choice", "choice": "meets", "probabilities": {"meets": 0.9, "unknown": 0.1}, "confidence": 0.8}}, "usage": {"input_tokens": 12, "output_tokens": 4}})
    }

    #[test]
    fn rejects_incompatible_incomplete_and_malformed_decisions() {
        let valid = response();
        assert!(validate(&serde_json::to_vec(&valid).unwrap(), &batch()).is_ok());
        let mut invalid = Vec::new();
        for (field, value) in [
            ("type", json!("noul")),
            ("choice", json!("invented")),
            ("confidence", json!(-0.1)),
            ("confidence", json!(1.1)),
            ("probabilities", json!({"meets": 0.2, "unknown": 0.1})),
            ("probabilities", json!({"meets": 0.2, "unknown": 0.8})),
            ("probabilities", json!({"meets": 1.2, "unknown": -0.2})),
            ("probabilities", json!({"meets": 1.0, "invented": 0.0})),
        ] {
            let mut value_copy = valid.clone();
            value_copy["answers"]["r0"][field] = value;
            invalid.push(value_copy);
        }
        let mut missing = valid.clone();
        missing["answers"] = json!({});
        invalid.push(missing);
        let mut unknown = valid.clone();
        unknown["answers"]["other"] = unknown["answers"]["r0"].clone();
        invalid.push(unknown);
        for key in ["model", "usage", "answers"] {
            let mut missing = valid.clone();
            missing.as_object_mut().unwrap().remove(key);
            invalid.push(missing);
        }
        for value in invalid {
            assert!(
                validate(&serde_json::to_vec(&value).unwrap(), &batch()).is_err(),
                "accepted {value}"
            );
        }
        assert!(validate(b"{bad", &batch()).is_err());
    }

    async fn server(
        statuses: Vec<u16>,
        body: String,
        declared_length: Option<usize>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for status in statuses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buffer = [0; 8192];
                    let count = socket.read(&mut buffer).await.unwrap();
                    if count == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buffer[..count]);
                    if let Some(header_end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..header_end]).to_lowercase();
                        let length: usize = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length: "))
                            .unwrap()
                            .parse()
                            .unwrap();
                        if bytes.len() >= header_end + 4 + length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8(bytes).unwrap());
                let header = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    declared_length.unwrap_or(body.len())
                );
                socket.write_all(header.as_bytes()).await.unwrap();
                let _ = socket.write_all(body.as_bytes()).await;
            }
            requests
        });
        (format!("http://{address}"), task)
    }

    #[tokio::test]
    async fn transport_bounds_retries_status_errors_and_response_bytes() {
        let client = client().unwrap();
        for (statuses, expected) in [
            (vec![429, 529, 200], None),
            (vec![429; 4], Some("unavailable")),
            (vec![401], Some("invalid_key")),
            (vec![422], Some("invalid_request")),
            (vec![500], Some("unavailable")),
        ] {
            let (url, server) = server(statuses.clone(), response().to_string(), None).await;
            let result = request(&client, &url, "test-key", &batch()).await;
            if let Some(expected) = expected {
                assert_eq!(result.unwrap_err().0, expected);
            } else {
                assert!(result.is_ok());
            }
            let requests = server.await.unwrap();
            assert_eq!(requests.len(), statuses.len());
            for request in requests {
                assert!(request
                    .to_lowercase()
                    .contains("authorization: bearer test-key"));
                assert!(!request
                    .split("\r\n\r\n")
                    .nth(1)
                    .unwrap()
                    .contains("test-key"));
            }
        }
        let (url, task) = server(vec![200], "x".into(), Some(MAX_RESPONSE + 1)).await;
        assert_eq!(
            request(&client, &url, "key", &batch())
                .await
                .unwrap_err()
                .0,
            "response_overflow"
        );
        task.await.unwrap();
        let (url, task) = server(vec![200], "{bad".into(), None).await;
        let (reason, raw) = request(&client, &url, "key", &batch()).await.unwrap_err();
        assert_eq!(reason, "malformed_output");
        assert_eq!(raw.unwrap(), b"{bad");
        task.await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let short_client = reqwest::Client::builder()
            .timeout(Duration::from_millis(20))
            .build()
            .unwrap();
        assert_eq!(
            request(&short_client, &format!("http://{address}"), "key", &batch())
                .await
                .unwrap_err()
                .0,
            "unavailable"
        );
    }

    #[test]
    fn extra_usage_keys_do_not_reject_an_otherwise_valid_response() {
        let mut value = response();
        value["usage"]["cache_tokens"] = json!(3);
        assert!(validate(&serde_json::to_vec(&value).unwrap(), &batch()).is_ok());
    }

    #[test]
    fn extra_envelope_fields_and_rounding_drift_do_not_reject_valid_decisions() {
        let mut value = response();
        value["id"] = json!("resp_1");
        value["answers"]["r0"]["reasoning"] = json!("extra forward-compat field");
        value["answers"]["r0"]["probabilities"] = json!({"meets": 0.66, "unknown": 0.33});
        assert!(validate(&serde_json::to_vec(&value).unwrap(), &batch()).is_ok());
    }

    #[tokio::test]
    async fn batched_fake_merges_chunks_above_the_request_limit() {
        let client = client().unwrap();
        let mut questions = BTreeMap::new();
        for i in 0..(MAX_QUESTIONS_PER_REQUEST + 10) {
            questions.insert(
                format!("r{i}"),
                Question::new(
                    json!("Match?"),
                    &[("meets", "Evidence"), ("unknown", "No evidence")],
                ),
            );
        }
        let batch = Batch {
            state: json!("Rust"),
            model: "jev-latest".into(),
            questions,
        };
        let merged = decide_batched(&client, "", &batch, Some("success"))
            .await
            .unwrap();
        assert_eq!(merged.answers.len(), MAX_QUESTIONS_PER_REQUEST + 10);
        assert_eq!(merged.model, "fake-jev");
    }

    #[tokio::test]
    async fn v2_filters_before_jev_and_retains_readable_decisions_on_failure() {
        let snapshots = [Snapshot { position: 0, source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(), byte_length: 18, modified_unix_ms: None }];
        let posting = "Benefits:\nCompetitive salary\nRequirements:\nRust systems\nRust systems.";
        // The success fake marks every retrieved pair meets, including V1's unfiltered benefit.
        for (version, count, score) in [(evaluation::Version::V1, 3, 100), (evaluation::Version::V2, 1, 100)] {
            let (_sender, receiver) = watch::channel(false);
            let mut events = Vec::new();
            let result = evaluate_with_mode(posting, &snapshots, version, &BTreeMap::new(), None, receiver,
                |event| events.push(event), Some("success".into())).await;
            assert_eq!(result.lifecycle, "completed");
            let report = result.report.unwrap();
            assert_eq!(report["criteria"].as_array().unwrap().len(), count);
            assert_eq!(report["score"], score);
            if version == evaluation::Version::V2 {
                assert!(matches!(&events[1].detail, RunEventDetail::RequirementsFiltered { .. }));
                let filter: Value = serde_json::from_slice(&result.diagnostics[0].content).unwrap();
                assert_eq!(filter["items"].as_array().unwrap().iter().filter(|i| i["included"] == true).count(), 1);
                // Classification request IDs in the saved provider response prove exclusions never reached Jev.
                let classes: Value = serde_json::from_slice(&result.diagnostics[1].content).unwrap();
                assert_eq!(classes["answers"].as_object().unwrap().len(), 1);
                assert!(classes["answers"].get("r0").is_none());
            }
        }
        let (_sender, receiver) = watch::channel(false);
        let failed = evaluate_with_mode(posting, &snapshots, evaluation::Version::V2,
            &BTreeMap::new(), None, receiver, |_| {}, Some("failure".into())).await;
        assert_eq!(failed.lifecycle, "failed");
        assert_eq!(failed.diagnostics[0].stream, "requirement_filter");
        let (_sender, receiver) = watch::channel(false);
        let empty = evaluate_with_mode("Benefits:\nFree lunch", &snapshots, evaluation::Version::V2,
            &BTreeMap::new(), None, receiver, |_| {}, Some("failure".into())).await;
        assert_eq!(empty.resolved_model.as_deref(), Some("not_called"));
        assert_eq!(empty.report.unwrap()["recommendation"], "Insufficient evidence");
    }

    #[tokio::test]
    async fn v2_recruiting_hook_never_reaches_classification_or_scoring() {
        let hook = "Du hast schon mal etwas mit KI gebaut, das danach wirklich jemand benutzt hat, und willst nicht wieder ein Praktikum, in dem du Folien formatierst?";
        let qualification = "Du hast schon etwas gebaut, das funktioniert hat.";
        let posting = format!("{hook}\nQualifikation\nWas du mitbringst\n{qualification}\nZeig es uns, das zählt mehr als jede Note.");
        let (_sender, receiver) = watch::channel(false);
        // Even a provider calling everything must_have cannot restore locally excluded text.
        let result = evaluate_with_mode(&posting, &[], evaluation::Version::V2,
            &BTreeMap::new(), None, receiver, |_| {}, Some("success".into())).await;
        assert_eq!(result.lifecycle, "completed");
        let classes: Value = serde_json::from_slice(&result.diagnostics[1].content).unwrap();
        assert!(classes["answers"].get("r0").is_none());
        assert_eq!(classes["answers"].as_object().unwrap().len(), 1);
        let report = result.report.unwrap();
        assert_eq!(report["criteria"].as_array().unwrap().len(), 1);
        assert_eq!(report["criteria"][0]["title"], qualification);
        assert_eq!(report["criteria"][0]["weight"], 100);
    }

    #[tokio::test]
    async fn v2_matches_only_classified_qualifications_and_preserves_corrections() {
        use crate::storage::QualificationVerdict::{Have, HaveNot};
        // Unknown headings/wording pass the local filter; provider classifications decide eligibility.
        let posting = "Build Rust services\nDu bist fit in Rust\nRust wäre ein Plus\nA Rust team\nContact Rust recruiting";
        let snapshots = [Snapshot { position: 0, source_path: "cv.md".into(),
            content: b"Rust".to_vec(), byte_length: 4, modified_unix_ms: None }];
        for version in [evaluation::Version::V1, evaluation::Version::V2] {
            let (_sender, receiver) = watch::channel(false);
            // Remembering a duty must not resurrect it as a V2 Criterion.
            let remembered = BTreeMap::from([("build rust services".into(), Have)]);
            let result = evaluate_with_mode(posting, &snapshots, version, &remembered, None, receiver,
                |_| {}, Some("classification_mix".into())).await;
            assert_eq!(result.lifecycle, "completed");
            let matching: Value = serde_json::from_slice(&result.diagnostics.last().unwrap().content).unwrap();
            assert_eq!(matching["answers"].as_object().unwrap().keys().filter(|id| id.contains("_c")).count(), if version == evaluation::Version::V2 { 2 } else { 3 });
            let report = result.report.unwrap();
            if version == evaluation::Version::V1 {
                assert_eq!(report["criteria"].as_array().unwrap().len(), 3);
                continue;
            }
            assert!(matching["answers"].get("r0_c0").is_none());
            assert!(matching["answers"].get("r1_c0").is_some());
            assert!(matching["answers"].get("r2_c0").is_some());
            assert_eq!(report["criteria"].as_array().unwrap().len(), 2);
            assert_eq!(report["uncertainty"], json!(["Du bist fit in Rust", "Rust wäre ein Plus"]));
            assert_eq!(report["criteria"][0]["weight"], 75);
            assert_eq!(report["criteria"][1]["weight"], 25);
            let corrected = evaluation::recalculate_report(&report, &[
                evaluation::Confirmation { criterion_index: 0, verdict: Have },
                evaluation::Confirmation { criterion_index: 1, verdict: HaveNot },
            ], &["cv.md".into()]).unwrap();
            assert_eq!(corrected["score"], 75);
            assert_eq!(corrected["criteria"][0]["status"], "meets");
            assert_eq!(corrected["criteria"][1]["status"], "misses");
            assert_eq!(corrected["criteria"][0]["qualification"]["source"], "confirmed_by_you");
            assert_eq!(corrected["actions"], json!([]));
            assert_eq!(report["score"], 0);
        }
    }

    #[tokio::test]
    async fn exact_qualifications_keep_precedence_and_memory_never_changes_classification_or_filter() {
        use crate::storage::QualificationVerdict::{Have, HaveNot};
        let remembered = BTreeMap::from([("german b2".into(), Have), ("rust systems".into(), HaveNot)]);
        let posting = "Requirements:\nGerman B2\nRust systems\nBenefits:\nFree lunch";
        for version in [evaluation::Version::V1, evaluation::Version::V2] {
            let (_sender, receiver) = watch::channel(false);
            let original = evaluate_with_mode(posting, &[], version, &BTreeMap::new(), None, receiver,
                |_| {}, Some("success".into())).await;
            let (_sender, receiver) = watch::channel(false);
            let resolved = evaluate_with_mode(posting, &[], version, &remembered, None, receiver,
                |_| {}, Some("success".into())).await;
            assert_eq!(resolved.lifecycle, "completed");
            let report = resolved.report.unwrap();
            assert_eq!(report["criteria"][0]["status"], "meets");
            assert_eq!(report["criteria"][1]["status"], "misses");
            assert_eq!(report["criteria"][0]["qualification"]["source"], "remembered");
            assert_eq!(report["score"], if version == evaluation::Version::V2 { 50 } else { 34 });
            // Any added matching decisions follow the unchanged classification/filter diagnostics.
            for (before, after) in original.diagnostics.iter().zip(&resolved.diagnostics) {
                assert_eq!(before.stream, after.stream);
                assert_eq!(before.content, after.content);
            }
            let (_sender, receiver) = watch::channel(false);
            let suggested = evaluate_with_mode("Requirements:\nGerman B2 certification", &[], version, &remembered, None, receiver,
                |_| {}, Some("success".into())).await;
            let report = suggested.report.unwrap();
            assert_eq!(report["criteria"][0]["suggestion"]["verdict"], "have");
            assert_eq!(report["criteria"][0]["status"], "unknown");
            assert_eq!(report["score"], 0);
            let (_sender, receiver) = watch::channel(false);
            let plain = evaluate_with_mode("Requirements:\nGerman B2 certification", &[], version, &BTreeMap::new(), None, receiver,
                |_| {}, Some("success".into())).await;
            assert_eq!(suggested.diagnostics.len(), plain.diagnostics.len() + 1);
            for (before, after) in plain.diagnostics.iter().zip(&suggested.diagnostics) {
                assert_eq!(before.stream, after.stream);
                assert_eq!(before.content, after.content);
            }
        }
    }

    #[tokio::test]
    async fn semantic_corrections_reach_matching_and_saved_reports_in_both_versions() {
        use crate::storage::QualificationVerdict::Have;
        let statement = "professional working proficiency in english";
        let remembered = BTreeMap::from([(statement.into(), Have)]);
        for version in [evaluation::Version::V1, evaluation::Version::V2] {
            let (_sender, receiver) = watch::channel(false);
            let result = evaluate_with_mode("Requirements:\nStrong English communication skills", &[], version,
                &remembered, None, receiver, |_| {}, Some("semantic_memory".into())).await;
            assert_eq!(result.lifecycle, "completed");
            let report = result.report.unwrap();
            assert_eq!(report["criteria"][0]["status"], "meets");
            assert_eq!(report["criteria"][0]["qualification"]["statement"], statement);
            assert_eq!(report["criteria"][0]["qualification"]["matchKind"], "semantic");
            assert_eq!(report["score"], 100);
            let matching: Value = serde_json::from_slice(&result.diagnostics.last().unwrap().content).unwrap();
            assert_eq!(matching["answers"]["r0_m0"]["choice"], "applies");
        }
    }

    #[tokio::test]
    async fn fake_pipeline_is_independent_of_opencode_and_cancellation_wins() {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "frozen.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        for (mode, lifecycle) in [
            ("success", "completed"),
            ("low_confidence", "completed"),
            ("failure", "failed"),
            ("rate_limit", "failed"),
            ("malformed", "failed"),
            ("incomplete", "incomplete"),
        ] {
            let (_sender, receiver) = watch::channel(false);
            let result = evaluate_with_mode(
                "Rust systems",
                &snapshots,
                evaluation::Version::V1,
                &BTreeMap::new(),
                None,
                receiver,
                |_| {},
                Some(mode.into()),
            )
            .await;
            assert_eq!(result.lifecycle, lifecycle);
            assert_eq!(result.contract_version, "jobfinder.jev.v1");
            assert_eq!(result.effort.as_deref(), Some("structured-decision"));
            if lifecycle == "completed" {
                assert_eq!(
                    result.report.unwrap()["score"],
                    if mode == "success" { 100 } else { 0 }
                );
                assert_eq!(result.resolved_model.as_deref(), Some("fake-jev"));
                assert_eq!(result.diagnostics.len(), 2);
                assert!(result
                    .diagnostics
                    .iter()
                    .all(|d| !String::from_utf8_lossy(&d.content).contains("frozen.md")));
            }
        }
        let (_sender, receiver) = watch::channel(true);
        let result = evaluate_with_mode(
            "Rust systems",
            &snapshots,
            evaluation::Version::V1,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        assert_eq!(result.lifecycle, "cancelled");
        assert!(result.report.is_none());
        let (sender, mut receiver) = watch::channel(false);
        let waiter = tokio::spawn(async move { cancelled(&mut receiver).await });
        sender.send_replace(false);
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(!waiter.is_finished());
        sender.send_replace(true);
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .unwrap()
            .unwrap();
    }
}
