use crate::{
    evaluation,
    opencode::{RunDiagnostic, RunEvent, RunEventDetail, RunOutput},
    setup::Diagnostic,
    storage::Snapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::watch;

#[allow(dead_code)]
const ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
use crate::provider::provider_id;
pub use crate::provider::Transport;
/// Conservative scoring policy, NOT measured calibration. Upstream confidence
/// is probability-derived, not necessarily the selected probability. Require
/// both at existing gates; tied choices supply no scoring evidence. Apply only
/// after recording raw responses, and never change legacy Jev semantics.
fn scoring_answers(
    provider: &str,
    mut answers: BTreeMap<String, Answer>,
) -> BTreeMap<String, Answer> {
    if matches!(
        provider,
        crate::provider::DECISION_PROVIDER_GEMINI
            | crate::provider::DECISION_PROVIDER_CLEF
            | crate::provider::DECISION_PROVIDER_CLEF_OMNI
            | crate::provider::DECISION_PROVIDER_LAYA
            | crate::provider::DECISION_PROVIDER_LOCAL
    ) {
        for answer in answers.values_mut() {
            let selected = answer.probabilities[&answer.choice];
            let tied = answer
                .probabilities
                .iter()
                .any(|(choice, probability)| choice != &answer.choice && *probability >= selected);
            answer.confidence = if tied {
                0.0
            } else {
                answer.confidence.min(selected)
            };
        }
    }
    answers
}
const MAX_REQUEST: usize = 2 * 1024 * 1024;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
// Token-limit rejections are split further; question count alone cannot bound tokens.
const MAX_QUESTIONS_PER_REQUEST: usize = 50;
/// Gemini meters input tokens per minute (50,000 on the no-cost tier), and a
/// request above that allowance is rejected however long the Run waits. 64 KiB
/// of serialized batch stays far below it at any plausible bytes-per-token
/// ratio and lets several requests share one minute.
const GEMINI_REQUEST_BUDGET: usize = 64 * 1024;
/// Seconds to wait after each consecutive Gemini rate-limit rejection. The
/// allowance only recovers as the minute window moves on, so the steps add up
/// to more than one full window before the request is given up.
const GEMINI_RATE_WAITS: [u64; 7] = [4, 8, 15, 15, 15, 15, 15];
const RUN_TIMEOUT_MS: u64 = 240_000;
/// A paced Gemini Run is bounded by the per-minute allowance, not by latency:
/// a large saved profile needs several minute windows on the no-cost tier.
const GEMINI_RUN_TIMEOUT_MS: u64 = 30 * 60_000;

fn request_budget(provider: &str) -> usize {
    if provider == crate::provider::DECISION_PROVIDER_GEMINI {
        GEMINI_REQUEST_BUDGET
    } else {
        MAX_REQUEST
    }
}

fn run_timeout(provider: &str, timeout_ms: Option<u64>) -> Duration {
    Duration::from_millis(timeout_ms.unwrap_or(
        if provider == crate::provider::DECISION_PROVIDER_GEMINI {
            GEMINI_RUN_TIMEOUT_MS
        } else {
            RUN_TIMEOUT_MS
        },
    ))
}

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
            // Each two-decimal probability can drift by 0.005, including in larger memory groups.
            || (answer.probabilities.values().sum::<f64>() - 1.0).abs()
                > (0.005 * question.criteria.len() as f64).max(0.011)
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

/// The JSON body of a rejected request, used only to tell a spent allocation
/// from a transient limit. Reads at most 8 KiB: an oversized or unreadable
/// body stays on the transient path.
async fn error_body(response: &mut reqwest::Response) -> Option<Value> {
    const MAX_ERROR_BODY: usize = 8192;
    if response
        .content_length()
        .is_some_and(|n| n > MAX_ERROR_BODY as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX_ERROR_BODY {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).ok()
}

/// Cloudflare documents HTTP 429 / 3036 as "Account limited":
/// https://developers.cloudflare.com/workers-ai/platform/errors/
/// The pricing docs specify reset at 00:00 UTC.
fn cloudflare_quota_exhausted(error: &Value) -> bool {
    error["success"] == false
        && error["errors"].as_array().is_some_and(|errors| {
            errors.iter().any(|error| {
                error["code"] == 3036
                    || error["message"].as_str().is_some_and(|message| {
                        message
                            .to_lowercase()
                            .contains("you have used up your daily free allocation")
                    })
            })
        })
}

/// Gemini answers HTTP 429 for both limits: `rate_limit_exceeded` recovers
/// within the minute window, `quota_exceeded` only at the daily reset.
fn gemini_quota_exhausted(error: &Value) -> bool {
    error["error"]["code"] == "quota_exceeded"
}

/// Providers may ask for a cooldown on a rejected request; cap it so one Run
/// cannot sleep past its own timeout.
fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let seconds = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(Duration::from_secs(seconds.min(30)))
}

/// One bounded request, as the readiness check needs it: a rate-limited
/// Provider is reported after a short backoff instead of being waited out.
async fn request(
    client: &reqwest::Client,
    provider: &str,
    endpoint: &str,
    key: &str,
    batch: &Batch,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    send(client, provider, endpoint, key, batch, false).await
}

/// `patient` is set for Evaluation requests: a Gemini rate-limit rejection is
/// then waited out across the minute window rather than failing the Run.
async fn send(
    client: &reqwest::Client,
    provider: &str,
    endpoint: &str,
    key: &str,
    batch: &Batch,
    patient: bool,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    if !crate::provider::is_safe_decision_endpoint(endpoint) {
        return Err(("invalid_request", None));
    }
    let raw = |bytes| Some(crate::provider::redacted_response(bytes, key));
    // Only the native Workers AI route uses its model selector and REST envelope.
    // Jev-compatible custom endpoints retain their existing wire contract.
    // The model selector follows the endpoint path so each hosted Provider
    // selects its own model; unknown paths stay on the Jev contract.
    let wire = crate::provider::wire(provider, endpoint);
    let cloudflare_model = match wire {
        crate::provider::Wire::Cloudflare(model) => Some(model),
        _ => None,
    };
    let gemini = matches!(wire, crate::provider::Wire::Gemini);
    let mut gemini_keys: Option<BTreeMap<String, String>> = None;
    let cloudflare = cloudflare_model.is_some();
    let mut payload = serde_json::to_value(batch).map_err(|_| ("invalid", None))?;
    if let Some(model) = cloudflare_model {
        payload["model"] = json!(model);
    }
    if gemini {
        let (wire_payload, keys) = gemini_payload(batch);
        payload = wire_payload;
        gemini_keys = Some(keys);
    }
    let body = serde_json::to_vec(&payload).map_err(|_| ("invalid", None))?;
    // Bounded serialized payload, including repeated per-question retrieval.
    if body.len() > MAX_REQUEST {
        return Err(("request_overflow", None));
    }
    let mut attempt = 0u32;
    let mut rate_waits = 0usize;
    loop {
        let request = client
            .post(endpoint)
            .header("Content-Type", "application/json")
            .body(body.clone());
        let request = if key.is_empty() {
            request
        } else if gemini {
            request.header("x-goog-api-key", key)
        } else {
            request.bearer_auth(key)
        };
        let mut response = request.send().await.map_err(|_| ("unavailable", None))?;
        let status = response.status().as_u16();
        match status {
            401 => return Err(("invalid_key", None)),
            402 => return Err(("payment_required", None)),
            403 if gemini => return Err(("invalid_key", None)),
            422 => return Err(("invalid_request", None)),
            429 | 529 => {
                let requested = if gemini { retry_after(&response) } else { None };
                let error = if status == 429 && (cloudflare || gemini) {
                    error_body(&mut response).await
                } else {
                    None
                };
                drop(response);
                // A spent daily allocation is not transient: report it at
                // once instead of burning backoff retries against the quota.
                // Provider error bodies stay out of diagnostics either way.
                if error.as_ref().is_some_and(|error| {
                    if gemini {
                        gemini_quota_exhausted(error)
                    } else {
                        cloudflare_quota_exhausted(error)
                    }
                }) {
                    return Err(("quota_exhausted", None));
                }
                let wait = if gemini && patient && status == 429 {
                    // Gemini's per-minute request and token allowances recover
                    // only as the window moves on, and its rejections carry no
                    // cooldown: sub-second backoff cannot outlast them. Wait
                    // in steps that together cover more than a full minute.
                    let Some(seconds) = GEMINI_RATE_WAITS.get(rate_waits) else {
                        return Err(("unavailable", None));
                    };
                    rate_waits += 1;
                    let unit = if cfg!(test) {
                        Duration::from_millis(1)
                    } else {
                        Duration::from_secs(1)
                    };
                    let step = unit * (*seconds as u32);
                    requested.map_or(step, |requested| requested.max(step))
                } else {
                    if attempt >= 3 {
                        return Err(("unavailable", None));
                    }
                    let jitter = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .subsec_millis()
                        % 200;
                    let backoff =
                        Duration::from_millis(250 * (1u64 << attempt) + u64::from(jitter));
                    attempt += 1;
                    requested.unwrap_or(backoff)
                };
                tokio::time::sleep(wait).await;
                continue;
            }
            200 | 400 => {}
            // Cloudflare documents HTTP 413 / 3006 as "Request too large":
            // https://developers.cloudflare.com/workers-ai/platform/errors/
            // Halving the batch and retrying is the correct response, the
            // same as a token-limit rejection.
            413 => return Err(("request_overflow", None)),
            500..=599 if gemini && attempt < 3 => {
                // Gemini can reject a heavy batch transiently; retrying keeps a
                // large Evaluation from failing on one provider-side hiccup.
                let requested = retry_after(&response);
                drop(response);
                tokio::time::sleep(
                    requested.unwrap_or_else(|| Duration::from_millis(500 * (1u64 << attempt))),
                )
                .await;
                attempt += 1;
                continue;
            }
            _ => return Err(("unavailable", None)),
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(("response_overflow", None));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ("unavailable", None))? {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(("response_overflow", None));
            }
            bytes.extend_from_slice(&chunk);
        }
        if status == 400 {
            let token_limit = serde_json::from_slice::<Value>(&bytes)
                .is_ok_and(|error| error["detail"]["error_type"] == "max_tokens_exceeded");
            // Cloudflare reports an over-context native request with its own
            // envelope (errors array, e.g. context/token/length messages) rather
            // than the token-limit shape above. Splitting the batch and retrying
            // is the correct response there too; anything else stays invalid.
            // Code 5007 ("No such model") is a configuration error, never overflow.
            let cloudflare_overflow = !token_limit
                && cloudflare
                && serde_json::from_slice::<Value>(&bytes).is_ok_and(|error| {
                    error["errors"].as_array().is_some_and(|errors| {
                        errors.iter().any(|error| {
                            error["code"] != 5007
                                && error["message"].as_str().is_some_and(|message| {
                                    let message = message.to_lowercase();
                                    [
                                        "context",
                                        "token",
                                        "too large",
                                        "too long",
                                        "maximum",
                                        "max_tokens",
                                        "length",
                                    ]
                                    .iter()
                                    .any(|marker| message.contains(marker))
                                })
                        })
                    })
                });
            // Gemini names the violated limit in an `error.message` instead of a
            // token-limit shape. A limit can be answered by splitting the batch,
            // so it must not be a terminal configuration error.
            let gemini_overflow = gemini
                && !token_limit
                && serde_json::from_slice::<Value>(&bytes).is_ok_and(|error| {
                    error["error"]["message"].as_str().is_some_and(|message| {
                        let message = message.to_lowercase();
                        [
                            "exceeds",
                            "maximum",
                            "too many",
                            "too long",
                            "too large",
                            "context window",
                            "token limit",
                        ]
                        .iter()
                        .any(|marker| message.contains(marker))
                    })
                });
            return Err((
                if token_limit || cloudflare_overflow || gemini_overflow {
                    "request_overflow"
                } else {
                    "invalid_request"
                },
                None,
            ));
        }
        let decision = if gemini {
            let envelope: Value = serde_json::from_slice(&bytes)
                .map_err(|_| ("malformed_output", raw(bytes.clone())))?;
            gemini_decision(&envelope, gemini_keys.as_ref())
                .ok_or_else(|| ("malformed_output", raw(bytes.clone())))?
        } else if cloudflare {
            let envelope: Value = serde_json::from_slice(&bytes)
                .map_err(|_| ("malformed_output", raw(bytes.clone())))?;
            if envelope["success"] != true {
                return Err(("unavailable", None));
            }
            serde_json::to_vec(&envelope["result"]).map_err(|_| ("malformed_output", None))?
        } else {
            bytes.clone()
        };
        let response = validate(&decision, batch).map_err(|reason| (reason, raw(bytes)))?;
        let validated = serde_json::to_vec(&response).unwrap_or_default();
        if crate::provider::contains_credential(&validated, key) {
            return Err(("malformed_output", raw(validated)));
        }
        return Ok(response);
    }
}

/// Gemini Decision 1 accepts text instructions only, so SystemOne's object
/// instructions become a question line plus the state IDs it references.
fn gemini_instructions(instructions: &Value) -> String {
    let Value::Object(fields) = instructions else {
        return gemini_text(instructions);
    };
    let mut text = fields
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    for (name, value) in fields
        .iter()
        .filter(|(name, _)| name.as_str() != "question")
    {
        text.push_str(&format!("\n{name}: {}", gemini_text(value)));
    }
    text
}

fn gemini_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        value => value.to_string(),
    }
}

/// Question keys must match `[A-Za-z0-9_-]{1,64}`; saved-qualification IDs are
/// prose, so map every batch ID to a safe unique key and map answers back.
fn gemini_key(id: &str, taken: &mut BTreeSet<String>) -> String {
    let base = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect::<String>();
    let base = if base.is_empty() {
        "question".to_owned()
    } else {
        base
    };
    let mut key = base.clone();
    let mut suffix = 1u32;
    while taken.contains(&key) {
        suffix += 1;
        let tail = format!("_{suffix}");
        key = format!(
            "{}{tail}",
            base.chars().take(64 - tail.len()).collect::<String>()
        );
    }
    taken.insert(key.clone());
    key
}

/// Gemini takes one shared `input` and text-only questions, so the SystemOne
/// `state` becomes that input and the batch `model` is replaced by its own ID.
fn gemini_payload(batch: &Batch) -> (Value, BTreeMap<String, String>) {
    let input = match &batch.state {
        Value::String(text) => text.clone(),
        state => format!("state = {state}"),
    };
    let mut taken = BTreeSet::new();
    let mut keys = BTreeMap::new();
    let mut questions = serde_json::Map::new();
    for (id, question) in &batch.questions {
        let key = gemini_key(id, &mut taken);
        keys.insert(key.clone(), id.clone());
        questions.insert(
            key,
            json!({
                "type": "choice",
                "instructions": gemini_instructions(&question.instructions),
                "criteria": question.criteria.iter()
                    .map(|(choice, description)| (choice.clone(), gemini_text(description)))
                    .collect::<BTreeMap<String, String>>(),
            }),
        );
    }
    (
        json!({
            "model": crate::provider::DECISION_MODEL_GEMINI,
            "input": input,
            "questions": questions,
        }),
        keys,
    )
}

/// Normalize the Decisions response into the validated SystemOne answer shape:
/// re-key answers by batch ID and stamp the model identity the Run records.
fn gemini_decision(envelope: &Value, keys: Option<&BTreeMap<String, String>>) -> Option<Vec<u8>> {
    let answers = envelope.get("answers")?.as_object()?;
    let mut mapped = serde_json::Map::new();
    for (key, answer) in answers {
        if !answer.is_object() {
            return None;
        }
        let mut answer = answer.clone();
        if answer.get("type").is_none() {
            answer["type"] = json!("choice");
        }
        let id = keys
            .and_then(|keys| keys.get(key))
            .cloned()
            .unwrap_or_else(|| key.clone());
        mapped.insert(id, answer);
    }
    let usage = envelope
        .get("usage")
        .and_then(Value::as_object)
        .map(|usage| {
            usage
                .iter()
                .filter_map(|(name, count)| count.as_u64().map(|count| (name.clone(), count)))
                .collect::<BTreeMap<String, u64>>()
        })
        .unwrap_or_default();
    let model = envelope
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .unwrap_or(crate::provider::DECISION_MODEL_GEMINI);
    serde_json::to_vec(&json!({ "model": model, "answers": mapped, "usage": usage })).ok()
}

#[cfg(test)]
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
        "quota_exhausted" => return Err(("quota_exhausted", None)),
        "payment_required" => return Err(("payment_required", None)),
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
                        "r0" => "responsibility",
                        "r2" => "nice_to_have",
                        "r3" => "context",
                        "r4" => "not_requirement",
                        _ => "must_have",
                    }
                } else {
                    "must_have"
                }
                .to_owned()
            } else if q.criteria.contains_key("meets") {
                if mode == "classification_mix" {
                    "unknown"
                } else {
                    "meets"
                }
                .to_owned()
            } else if q.criteria.contains_key("explicit") {
                "unknown".into()
            } else if q.instructions["memory_id"].is_string() {
                if q.criteria.contains_key("equivalent") {
                    if mode == "semantic_memory" {
                        "equivalent"
                    } else {
                        "different"
                    }
                } else if mode == "semantic_memory" && !id.ends_with("_partial") {
                    "applies"
                } else {
                    "unknown"
                }
                .into()
            } else if q.criteria.contains_key("covered") {
                "covered".into()
            } else if let Some(ids) = q.instructions["memory_ids"].as_array() {
                if mode == "semantic_memory" {
                    ids[0].as_str().unwrap()
                } else {
                    "unknown"
                }
                .into()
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
    provider: &str,
    endpoint: &str,
    key: &str,
    batch: &Batch,
    mode: Option<&str>,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    match mode {
        Some(mode) => fake(batch, mode),
        None => send(client, provider, endpoint, key, batch, true).await,
    }
}

fn scoped_batch(batch: &Batch, ids: &[String]) -> Batch {
    let questions: BTreeMap<_, _> = ids
        .iter()
        .map(|id| (id.clone(), batch.questions[id].clone()))
        .collect();
    let mut state = batch.state.clone();
    for (field, references) in [
        ("posting_segments", &["segment_id", "requirement_id"][..]),
        ("career_chunks", &["chunk_id"][..]),
        ("saved_qualifications", &["memory_ids", "memory_id"][..]),
    ] {
        let referenced = questions
            .values()
            .flat_map(|question| {
                references.iter().flat_map(move |name| {
                    let reference = &question.instructions[*name];
                    reference.as_str().into_iter().chain(
                        reference
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str),
                    )
                })
            })
            .collect::<BTreeSet<_>>();
        if let Some(entries) = state.get_mut(field).and_then(Value::as_object_mut) {
            entries.retain(|id, _| referenced.contains(id.as_str()));
        }
    }
    Batch {
        state,
        model: batch.model.clone(),
        questions,
    }
}

/// Packs questions in ID order into requests of at most
/// `MAX_QUESTIONS_PER_REQUEST` questions and `budget` serialized bytes.
fn request_batches(batch: &Batch, budget: usize) -> Result<Vec<Batch>, &'static str> {
    if batch.questions.is_empty() {
        return Ok(vec![batch.clone()]);
    }
    let size = |sub: &Batch| {
        serde_json::to_vec(sub)
            .map(|bytes| bytes.len())
            .map_err(|_| "invalid")
    };
    let mut batches = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    let mut current = None;
    for id in batch.questions.keys() {
        ids.push(id.clone());
        let mut sub = scoped_batch(batch, &ids);
        if ids.len() > 1 && (ids.len() > MAX_QUESTIONS_PER_REQUEST || size(&sub)? > budget) {
            batches.extend(current.take());
            ids = vec![id.clone()];
            sub = scoped_batch(batch, &ids);
        }
        // One question cannot be split: it is still sent above a smaller
        // pacing budget, but never above the hard request cap.
        if ids.len() == 1 && size(&sub)? > MAX_REQUEST {
            return Err("request_overflow");
        }
        current = Some(sub);
    }
    batches.extend(current);
    Ok(batches)
}

async fn decide_batched(
    client: &reqwest::Client,
    provider: &str,
    endpoint: &str,
    key: &str,
    batch: &Batch,
    mode: Option<&str>,
) -> Result<Response, (&'static str, Option<Vec<u8>>)> {
    // Bounded parallelism across batches: at most MAX_CONCURRENT_REQUESTS in
    // flight. Merging is order-free (answers keyed by ID, usage summed, model
    // identical), so completion order changes nothing. A terminal error aborts
    // the rest and propagates exactly as the serial loop did: quota stops the
    // Run, overflow halves requeue, and nothing retries behind a spent quota.
    const MAX_CONCURRENT_REQUESTS: usize = 4;
    // Gemini bills every request's shared input against a per-minute token
    // budget, so overlapping requests can only overshoot it: send one at a time.
    let in_flight_limit = if provider == crate::provider::DECISION_PROVIDER_GEMINI {
        1
    } else {
        MAX_CONCURRENT_REQUESTS
    };
    let mut answers = BTreeMap::new();
    let mut usage: BTreeMap<String, u64> = BTreeMap::new();
    let mut model: Option<String> = None;
    let mut pending = request_batches(batch, request_budget(provider))
        .map_err(|reason| (reason, None))?
        .into_iter()
        .rev()
        .collect::<Vec<_>>();
    let mut in_flight = tokio::task::JoinSet::new();
    while !pending.is_empty() || !in_flight.is_empty() {
        while !pending.is_empty() && in_flight.len() < in_flight_limit {
            let sub = pending.pop().unwrap();
            let (owned_client, owned_provider, owned_endpoint, owned_key, owned_mode) = (
                client.clone(),
                provider.to_owned(),
                endpoint.to_owned(),
                key.to_owned(),
                mode.map(str::to_owned),
            );
            in_flight.spawn(async move {
                let result = decide(
                    &owned_client,
                    &owned_provider,
                    &owned_endpoint,
                    &owned_key,
                    &sub,
                    owned_mode.as_deref(),
                )
                .await;
                (sub, result)
            });
        }
        let (sub, result) = in_flight
            .join_next()
            .await
            .expect("join_next on a non-empty set")
            .map_err(|_| ("unavailable", None))?;
        match result {
            Err(("request_overflow", _)) if sub.questions.len() > 1 => {
                let ids = sub.questions.keys().cloned().collect::<Vec<_>>();
                let (first, second) = ids.split_at(ids.len() / 2);
                pending.push(scoped_batch(&sub, second));
                pending.push(scoped_batch(&sub, first));
            }
            Err((reason, raw)) => {
                in_flight.abort_all();
                return Err((reason, raw));
            }
            Ok(response) => {
                model.get_or_insert(response.model);
                answers.extend(response.answers);
                for (k, v) in response.usage {
                    *usage.entry(k).or_insert(0) += v;
                }
            }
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

#[allow(dead_code)]
pub async fn evaluate<F>(
    posting: &str,
    snapshots: &[Snapshot],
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
    remembered: &BTreeMap<String, crate::storage::QualificationVerdict>,
    timeout_ms: Option<u64>,
    cancellation: watch::Receiver<bool>,
    publish: F,
    mode: Option<String>,
) -> RunOutput
where
    F: FnMut(RunEvent),
{
    evaluate_with_transport(
        &Transport::jev(),
        posting,
        snapshots,
        remembered,
        timeout_ms,
        cancellation,
        publish,
        mode,
    )
    .await
}

// Eight distinct transport/evaluation inputs; bundling would churn every caller for no behavior gain.
#[allow(clippy::too_many_arguments)]
pub async fn evaluate_with_transport<F>(
    transport: &Transport,
    posting: &str,
    snapshots: &[Snapshot],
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
    let timeout = run_timeout(&transport.provider, timeout_ms);
    let work = async {
        let transport = &transport.validated().map_err(|error| error.code)?;
        let (mut requirements, filter) = evaluation::filter::prepare(posting);
        diagnostics.push(RunDiagnostic {
            stream: "requirement_filter",
            content: serde_json::to_vec(&filter).unwrap(),
        });
        publish(event(RunEventDetail::RequirementsFiltered { filter }));
        let prepared = transport
            .prepare(mode.is_some())
            .map_err(|error| error.code)?;
        let transport = &prepared.transport;
        let key = &prepared.key;
        let endpoint = &transport.endpoint;
        let client = &prepared.client;
        let (chunks, unsupported) = evaluation::chunks(snapshots);
        let mut classes = BTreeMap::new();
        let mut matches = BTreeMap::new();
        let mut model = "not_called".to_string();
        if !requirements.is_empty() {
            let response = match decide_batched(
                client,
                &transport.provider,
                endpoint,
                key,
                &evaluation::classification(&requirements),
                mode.as_deref(),
            )
            .await
            {
                Ok(response) => response,
                Err((reason, raw)) => {
                    if let Some(bytes) = raw {
                        diagnostics.push(RunDiagnostic {
                            stream: provider_id(&transport.provider),
                            content: bytes,
                        });
                    }
                    return Err(reason);
                }
            };
            diagnostics.push(RunDiagnostic {
                stream: provider_id(&transport.provider),
                content: serde_json::to_vec(&response).unwrap(),
            });
            model = response.model;
            classes = response.answers;
            // The same subset reaches matching, weights, reports, and remembered qualifications.
            requirements
                .retain(|r| matches!(classes[&r.id].choice.as_str(), "must_have" | "nice_to_have"));
            publish(event(RunEventDetail::Activity {
                timestamp: 0,
                activity: "classified",
            }));
            let batch = evaluation::matching(&requirements, &classes, &chunks, remembered);
            if batch.state["saved_qualifications"]
                .as_object()
                .is_some_and(|entries| !entries.is_empty())
            {
                diagnostics.push(RunDiagnostic {
                    stream: "qualification_profile",
                    content: serde_json::to_vec(&batch.state["saved_qualifications"]).unwrap(),
                });
            }
            if !batch.questions.is_empty() {
                let response = match decide_batched(
                    client,
                    &transport.provider,
                    endpoint,
                    key,
                    &batch,
                    mode.as_deref(),
                )
                .await
                {
                    Ok(response) => response,
                    Err((reason, raw)) => {
                        if let Some(bytes) = raw {
                            diagnostics.push(RunDiagnostic {
                                stream: provider_id(&transport.provider),
                                content: bytes,
                            });
                        }
                        return Err(reason);
                    }
                };
                diagnostics.push(RunDiagnostic {
                    stream: provider_id(&transport.provider),
                    content: serde_json::to_vec(&response).unwrap(),
                });
                model = response.model;
                if batch.questions.values().any(|q| {
                    q.instructions["memory_ids"]
                        .as_array()
                        .is_some_and(|ids| ids.len() + 2 == 20)
                }) {
                    let recall = batch.questions.iter().filter(|(_, q)| q.instructions["memory_ids"].is_array())
                        .map(|(id, q)| {
                            let answer = &response.answers[id];
                            json!({"question_id": id, "memory_ids": q.instructions["memory_ids"],
                                "options": q.criteria.len(), "choice": answer.choice,
                                "confidence": answer.confidence, "selected_probability": answer.probabilities[&answer.choice]})
                        }).collect::<Vec<_>>();
                    diagnostics.push(RunDiagnostic {
                        stream: "qualification_recall",
                        content: serde_json::to_vec(&recall).unwrap(),
                    });
                }
                matches = scoring_answers(&transport.provider, response.answers);
                publish(event(RunEventDetail::Activity {
                    timestamp: 0,
                    activity: "matched",
                }));
            }
            // ID discovery is not applicability confidence. Verify sources independently,
            // then compose only verified positive components when a compound needs them.
            for compose in [false, true] {
                let batch = if compose {
                    evaluation::qualification_composition(
                        &requirements,
                        &classes,
                        remembered,
                        &matches,
                    )
                } else {
                    evaluation::qualification_verification(
                        &requirements,
                        &classes,
                        remembered,
                        &matches,
                    )
                };
                if batch.questions.is_empty() {
                    continue;
                }
                let response = decide_batched(
                    client,
                    &transport.provider,
                    endpoint,
                    key,
                    &batch,
                    mode.as_deref(),
                )
                .await
                .map_err(|(reason, raw)| {
                    if let Some(bytes) = raw {
                        diagnostics.push(RunDiagnostic {
                            stream: provider_id(&transport.provider),
                            content: bytes,
                        });
                    }
                    reason
                })?;
                diagnostics.push(RunDiagnostic {
                    stream: provider_id(&transport.provider),
                    content: serde_json::to_vec(&response).unwrap(),
                });
                model = response.model;
                matches.extend(scoring_answers(&transport.provider, response.answers));
            }
        }
        let report = evaluation::build_report_with_qualifications(
            &requirements,
            &chunks,
            &classes,
            &matches,
            unsupported,
            remembered,
            &BTreeMap::new(),
        )
        .ok_or("rejected_output")?;
        let mut result = output("completed");
        result.resolved_model = Some(model);
        result.report = Some(report);
        Ok::<_, &'static str>(result)
    };
    let mut result = tokio::select! {
        biased;
        _ = cancelled(&mut cancellation) => output("cancelled"),
        result = tokio::time::timeout(timeout, work) => match result {
            Ok(Ok(output)) => output,
            Ok(Err(reason)) => output(reason),
            Err(_) => output("timed_out"),
        }
    };
    result.diagnostics = diagnostics;
    result
}

pub async fn diagnostic_for(transport: &Transport) -> Diagnostic {
    // The readiness check always sends the fixed connection-check string only;
    // Career Materials and snapshots never leave the device on this path.
    let prepared = match transport.prepare(false) {
        Ok(prepared) => prepared,
        Err(error) => return error.diagnostic(&transport.provider),
    };
    let batch = Batch {
        state: json!("connection check"),
        model: "jev-latest".into(),
        questions: BTreeMap::from([(
            "check".into(),
            // Cloudflare choice questions require 2-255 options; a single
            // option is rejected with 400 before validation can succeed.
            Question::new(
                json!("Choose ready."),
                &[
                    ("ready", "Connection check"),
                    ("not_ready", "Connection failed"),
                ],
            ),
        )]),
    };
    let result = request(
        &prepared.client,
        &prepared.transport.provider,
        &prepared.transport.endpoint,
        &prepared.key,
        &batch,
    )
    .await;
    crate::provider::readiness_result(
        &prepared.transport.provider,
        result.map(|_| ()).map_err(|(reason, _)| reason),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::provider::native_cloudflare_model;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn manual_community_transport_requires_recipient_consent_before_any_send() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        let transport = Transport {
            provider: "laya".into(),
            endpoint,
            ..Transport::jev()
        };
        let check = diagnostic_for(&transport).await;
        assert_eq!(check.status, "invalid");
        let (_sender, receiver) = watch::channel(false);
        let run = evaluate_with_transport(
            &transport,
            "Rust experience",
            &[],
            &BTreeMap::new(),
            Some(100),
            receiver,
            |_| {},
            None,
        )
        .await;
        assert_eq!(run.outcome, "community_consent_required");
        assert!(run.report.is_none());
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err(),
            "neither readiness nor evaluation may contact an unacknowledged recipient"
        );
        let stale = Transport {
            community_consent_endpoint: Some("https://previous.example/v1/systemone".into()),
            ..transport.clone()
        };
        assert_eq!(diagnostic_for(&stale).await.status, "invalid");
        let (_sender, receiver) = watch::channel(false);
        let run = evaluate_with_transport(
            &stale,
            "Rust experience",
            &[],
            &BTreeMap::new(),
            Some(100),
            receiver,
            |_| {},
            None,
        )
        .await;
        assert_eq!(run.outcome, "community_consent_required");
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
        for (provider, endpoint, consent) in [
            ("jev", "https://API.LAYA.COMMUNITY:443/v1/systemone", None),
            ("custom", "https://api.laya.community./v1/systemone", None),
            (
                "jev",
                "https://API.LAYA.COMMUNITY:443/v1/systemone",
                Some("https://api.laya.community/v1/systemone"),
            ),
            ("laya", "", None),
        ] {
            let relabeled = Transport {
                provider: provider.into(),
                endpoint: endpoint.into(),
                community_consent_endpoint: consent.map(str::to_owned),
            };
            assert_eq!(diagnostic_for(&relabeled).await.status, "invalid");
            let (_sender, receiver) = watch::channel(false);
            let run = evaluate_with_transport(
                &relabeled,
                "Rust experience",
                &[],
                &BTreeMap::new(),
                Some(100),
                receiver,
                |_| {},
                None,
            )
            .await;
            assert_eq!(run.outcome, "community_consent_required");
        }
    }

    // The OS-credential stand-in is process-global; serialize the tests that
    // set the clef-flash key so the missing-key assertion stays deterministic.
    pub(crate) fn clef_key_lock() -> &'static std::sync::Mutex<()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        &LOCK
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn cloudflare_templates_require_account_setup_before_readiness_or_execution() {
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
        for provider in ["clef-flash", "clef-omni"] {
            let transport = Transport {
                provider: provider.into(),
                endpoint: String::new(),
                ..Transport::jev()
            };
            let check = diagnostic_for(&transport).await;
            assert_eq!((check.id, check.status), (provider, "invalid"));
            assert!(check.message.contains("ACCOUNT_ID"), "{}", check.message);
            let (_sender, receiver) = watch::channel(false);
            let run = evaluate_with_transport(
                &transport,
                "Rust experience",
                &[],
                &BTreeMap::new(),
                Some(100),
                receiver,
                |_| {},
                None,
            )
            .await;
            assert_eq!(run.outcome, "provider_setup_required");
            assert!(run.report.is_none());
        }
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn credential_echoes_never_enter_returned_models_or_raw_diagnostics() {
        let _guard = clef_key_lock().lock().unwrap();
        let key = "private-fixture-key";
        crate::secrets::set(crate::secrets::CLEF, key).unwrap();
        let classification = json!({"model": "fixture-model", "answers": {"r0": {
            "type": "choice", "choice": "must_have", "confidence": 1.0,
            "probabilities": {"must_have": 1.0, "nice_to_have": 0.0, "responsibility": 0.0, "context": 0.0, "not_requirement": 0.0},
        }}, "usage": {}});
        let mut model_echo = classification.clone();
        model_echo["model"] = json!(key);
        let mut usage_echo = classification;
        usage_echo["usage"][key] = json!(1);
        for body in [
            format!("{{bad response: {key}"),
            model_echo.to_string(),
            usage_echo.to_string(),
            r#"{"error":"\u0070rivate-fixture-key"}"#.into(),
            r#"{"error":"\u0070rivate-fixture-key""#.into(),
            r#"{"error":"\u0070rivate-fixture-key"#.into(),
        ] {
            let (url, server) = server_replies(vec![(200, body)], None).await;
            let (_sender, receiver) = watch::channel(false);
            let result = evaluate_with_transport(
                &Transport {
                    provider: "clef-flash".into(),
                    endpoint: url,
                    ..Transport::jev()
                },
                "Requirements:\nRust experience",
                &[],
                &BTreeMap::new(),
                Some(1000),
                receiver,
                |_| {},
                None,
            )
            .await;
            server.await.unwrap();
            assert_eq!(result.outcome, "malformed_output");
            assert!(result.resolved_model.is_none() && result.report.is_none());
            for diagnostic in result.diagnostics {
                let content = String::from_utf8_lossy(&diagnostic.content);
                assert!(
                    !content.contains(key) && !content.contains(r#"\u0070rivate-fixture-key"#),
                    "credential echoed in diagnostics"
                );
            }
        }
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
    }

    #[test]
    fn gemini_wire_flattens_state_and_keeps_question_references() {
        let mut batch = batch();
        batch.questions.insert(
            "r0_memory1_aws experience".into(),
            Question::new(
                json!({"question": "Does it apply?", "memory_id": "aws experience"}),
                &[("applies", "Yes"), ("unknown", "No")],
            ),
        );
        let (payload, keys) = gemini_payload(&batch);
        assert_eq!(payload["model"], "gemini-decision-1");
        assert_eq!(payload["input"], "Rust");
        assert_eq!(payload["questions"]["r0"]["instructions"], "Match?");
        let key = keys
            .iter()
            .find(|(_, id)| id.as_str() == "r0_memory1_aws experience")
            .unwrap()
            .0;
        assert!(
            key.len() <= 64
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "{key}"
        );
        let instructions = payload["questions"][key.as_str()]["instructions"]
            .as_str()
            .unwrap();
        assert!(
            instructions.contains("Does it apply?")
                && instructions.contains("memory_id: aws experience"),
            "{instructions}"
        );
        assert_eq!(
            payload["questions"][key.as_str()]["criteria"]["applies"],
            "Yes"
        );
        // Object state is labelled so `state...` references in the prompts still read.
        batch.state = json!({"posting_segments": {}});
        assert_eq!(
            gemini_payload(&batch).0["input"],
            "state = {\"posting_segments\":{}}"
        );
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn gemini_readiness_uses_decisions_wire_and_reports_hosted_privacy() {
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::GEMINI, "test-gemini-key").unwrap();
        let ready = json!({"answers": {"check": {"choice": "ready",
            "probabilities": {"ready": 1.0, "not_ready": 0.0}, "confidence": 1.0}}, "usage": {"input_tokens": 12}});
        let (url, server) = server_replies(vec![(200, ready.to_string())], None).await;
        let check = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_GEMINI.into(),
            endpoint: url,
            ..Transport::jev()
        })
        .await;
        assert_eq!((check.id, check.status), ("gemini", "ready"));
        assert!(
            check.message.contains("leave the device"),
            "hosted privacy hidden: {}",
            check.message
        );
        let requests = server.await.unwrap();
        let sent = String::from_utf8_lossy(requests[0].as_bytes()).to_lowercase();
        assert!(
            sent.contains("x-goog-api-key: test-gemini-key"),
            "missing Google auth header"
        );
        assert!(!sent.contains("authorization: bearer"));
        let body: Value =
            serde_json::from_str(requests[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "gemini-decision-1");
        assert_eq!(body["input"], "connection check");
        assert_eq!(body["questions"]["check"]["instructions"], "Choose ready.");
        assert!(body.get("state").is_none());
        crate::secrets::set(crate::secrets::GEMINI, "").unwrap();
    }

    fn gemini_error(code: &str) -> String {
        json!({"error": {"code": code, "message": "Limit reached."}}).to_string()
    }

    #[tokio::test]
    async fn gemini_evaluation_requests_wait_out_the_minute_rate_limit() {
        let client = client().unwrap();
        let answered = json!({"answers": {"r0": {"choice": "meets",
            "probabilities": {"meets": 0.9, "unknown": 0.1}, "confidence": 0.8}}, "usage": {"input_tokens": 12}});
        // Six rejections outlast the four attempts a transient error gets.
        let mut replies = vec![(429, gemini_error("rate_limit_exceeded")); 6];
        replies.push((200, answered.to_string()));
        let (url, server) = server_replies(replies, None).await;
        let response = decide(&client, "gemini", &url, "test-key", &batch(), None)
            .await
            .unwrap();
        assert_eq!(response.answers["r0"].choice, "meets");
        assert_eq!(server.await.unwrap().len(), 7);
        // The wait is bounded: a limit that never lifts still ends the Run.
        let attempts = GEMINI_RATE_WAITS.len() + 1;
        let (url, server) = server_replies(
            vec![(429, gemini_error("rate_limit_exceeded")); attempts],
            None,
        )
        .await;
        assert_eq!(
            decide(&client, "gemini", &url, "test-key", &batch(), None)
                .await
                .unwrap_err()
                .0,
            "unavailable"
        );
        assert_eq!(server.await.unwrap().len(), attempts);
        // The readiness check reports a rate-limited Provider instead of waiting.
        let (url, server) =
            server_replies(vec![(429, gemini_error("rate_limit_exceeded")); 4], None).await;
        assert_eq!(
            request(&client, "gemini", &url, "test-key", &batch())
                .await
                .unwrap_err()
                .0,
            "unavailable"
        );
        assert_eq!(server.await.unwrap().len(), 4);
    }

    #[tokio::test]
    async fn gemini_spent_daily_quota_stops_without_retrying() {
        let (url, server) = server_replies(vec![(429, gemini_error("quota_exceeded"))], None).await;
        let (reason, raw) = decide(
            &client().unwrap(),
            "gemini",
            &url,
            "test-key",
            &batch(),
            None,
        )
        .await
        .unwrap_err();
        assert_eq!((reason, raw), ("quota_exhausted", None));
        assert_eq!(server.await.unwrap().len(), 1);
        let check = crate::provider::readiness_result("gemini", Err("quota_exhausted"));
        assert_eq!((check.id, check.status), ("gemini", "unavailable"));
        assert!(
            check.message.contains("daily request allowance"),
            "{}",
            check.message
        );
    }

    #[tokio::test]
    async fn gemini_matching_is_sized_and_paced_for_the_minute_token_allowance() {
        let requirements = evaluation::requirements("Strong English communication skills");
        let classes = fake(&evaluation::classification(&requirements), "success")
            .unwrap()
            .answers;
        let remembered = (0..405)
            .map(|index| {
                (
                    format!("saved qualification {index} {}", "word ".repeat(60)),
                    crate::storage::QualificationVerdict::Have,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let batch = evaluation::matching(&requirements, &classes, &[], &remembered);
        // Other Providers take this batch in one request; on Gemini that one
        // request alone would exceed the per-minute allowance and never pass.
        assert_eq!(
            request_batches(&batch, request_budget("jev"))
                .unwrap()
                .len(),
            1
        );
        assert!(serde_json::to_vec(&batch).unwrap().len() > 3 * GEMINI_REQUEST_BUDGET);
        let batches = request_batches(&batch, request_budget("gemini")).unwrap();
        assert!(batches.len() > 3);
        for sub in &batches {
            assert!(
                sub.questions.len() == 1
                    || serde_json::to_vec(sub).unwrap().len() <= GEMINI_REQUEST_BUDGET
            );
        }
        assert_eq!(
            batches
                .iter()
                .flat_map(|sub| sub.questions.keys())
                .collect::<BTreeSet<_>>()
                .len(),
            batch.questions.len()
        );

        // The mock meters like the hosted tier: an oversized request is never
        // admitted, and every third call lands in an exhausted minute.
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        let (url, server) = server_dynamic(move |sent| {
            let call = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if sent.to_string().len() > 2 * GEMINI_REQUEST_BUDGET || call % 3 == 1 {
                return (429, gemini_error("rate_limit_exceeded"));
            }
            let answers = sent["questions"].as_object().unwrap().iter().map(|(key, question)| {
                let options = question["criteria"].as_object().unwrap();
                let choice = options.keys().next().unwrap().clone();
                let probabilities = options.keys()
                    .map(|option| (option.clone(), if *option == choice { 1.0 } else { 0.0 }))
                    .collect::<BTreeMap<_, _>>();
                (key.clone(), json!({"choice": choice, "probabilities": probabilities, "confidence": 0.9}))
            }).collect::<BTreeMap<_, _>>();
            (200, json!({"answers": answers, "usage": {"input_tokens": 100}}).to_string())
        }, usize::MAX).await;
        let merged = decide_batched(&client().unwrap(), "gemini", &url, "test-key", &batch, None)
            .await
            .unwrap();
        server.abort();
        assert_eq!(merged.answers.len(), batch.questions.len());
        assert_eq!(merged.model, "gemini-decision-1");
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) > batches.len(),
            "no request was rate limited"
        );
    }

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

    #[tokio::test]
    async fn remote_plaintext_request_is_rejected_before_connecting() {
        // Map a remote hostname to a disposable listener: accepting the URL
        // would expose the key and batch to it even without external network.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .resolve("remote.example", address)
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let endpoint = format!("http://remote.example:{}/v1/systemone", address.port());
        let result = request(&client, "jev", &endpoint, "private-key", &batch()).await;
        assert!(matches!(result, Err(("invalid_request", None))));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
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
        server_replies(
            statuses
                .into_iter()
                .map(|status| (status, body.clone()))
                .collect(),
            declared_length,
        )
        .await
    }

    async fn server_replies(
        replies: Vec<(u16, String)>,
        declared_length: Option<usize>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, body) in replies {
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

    /// Order-independent mock: the reply is computed from the request body, so
    /// concurrently in-flight batches cannot receive each other's scripted
    /// replies. Strictly-sequenced `server_replies` scripts go stale as soon
    /// as more than one batch is in flight.
    async fn server_dynamic(
        handler: impl Fn(Value) -> (u16, String) + Send + Sync + 'static,
        max_requests: usize,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for _ in 0..max_requests {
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
                let sent: Value = serde_json::from_str(
                    requests.last().unwrap().split("\r\n\r\n").nth(1).unwrap(),
                )
                .unwrap();
                let (status, body) = handler(sent);
                let header = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(header.as_bytes()).await.unwrap();
                let _ = socket.write_all(body.as_bytes()).await;
            }
            requests
        });
        (format!("http://{address}"), task)
    }

    #[test]
    fn transport_defaults_to_gemini_alongside_the_hardcoded_path() {
        assert_eq!(
            Transport::jev(),
            Transport {
                provider: "gemini".into(),
                endpoint: "https://generativelanguage.googleapis.com/v1beta/decisions".into(),
                community_consent_endpoint: None,
            }
        );
        let empty = crate::setup::Config {
            schema_version: 2,
            repository: String::new(),
            working_directory: String::new(),
            career_material_paths: Vec::new(),
            english_primary_cv_path: None,
            german_primary_cv_path: None,
            prepared_paragraphs_path: None,
            primary_cvs_configured: false,
            db_host: "127.0.0.1".into(),
            db_port: 5432,
            db_name: String::new(),
            db_user: String::new(),
            password_env: String::new(),
            decision_provider: String::new(),
            decision_endpoint: String::new(),
            community_consent_endpoint: None,
            document_generator: crate::setup::default_document_generator(),
        };
        assert_eq!(Transport::from_config(&empty), Transport::jev());
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn clef_flash_readiness_uses_connection_check_only_and_reports_hosted_privacy() {
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
        let missing = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
            endpoint: "http://127.0.0.1:9/v1/systemone".into(),
            ..Transport::jev()
        })
        .await;
        assert_eq!(missing.id, "clef-flash");
        assert_eq!(missing.status, "missing");
        crate::secrets::set(crate::secrets::CLEF, "test-clef-key").unwrap();
        let ready = json!({"model": "clef-flash-1", "answers": {"check": {
            "type": "choice", "choice": "ready", "probabilities": {"ready": 1.0, "not_ready": 0.0}, "confidence": 1.0,
        }}, "usage": {"input_tokens": 12, "output_tokens": 4}});
        let (url, server) = server_replies(vec![(200, ready.to_string())], None).await;
        let check = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
            endpoint: url,
            ..Transport::jev()
        })
        .await;
        assert_eq!((check.id, check.status), ("clef-flash", "ready"));
        assert!(
            check.message.contains("leave the device"),
            "hosted privacy hidden: {}",
            check.message
        );
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 1);
        let body = requests[0].split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(
            body.contains("connection check"),
            "readiness sent no check string: {body}"
        );
        assert!(
            !body.contains("career") && !body.contains("snapshot"),
            "readiness leaked career text: {body}"
        );
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn clef_flash_failed_readiness_is_actionable_and_sends_no_career_text() {
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "test-clef-key").unwrap();
        let (url, server) = server_replies(
            vec![
                (401, "SECRET server details".into()),
                (500, "SECRET server details".into()),
            ],
            None,
        )
        .await;
        let transport = Transport {
            provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
            endpoint: url,
            ..Transport::jev()
        };
        let rejected = diagnostic_for(&transport).await;
        assert_eq!((rejected.id, rejected.status), ("clef-flash", "invalid"));
        assert!(
            rejected.message.contains("Replace it"),
            "auth failure needs replace-key guidance: {}",
            rejected.message
        );
        let down = diagnostic_for(&transport).await;
        assert_eq!((down.id, down.status), ("clef-flash", "unavailable"));
        assert!(
            down.message.contains("connectivity"),
            "service failure needs connectivity guidance: {}",
            down.message
        );
        assert!(
            down.message.contains("recheck automatically"),
            "service failure needs automatic-recheck note: {}",
            down.message
        );
        assert!(!down.message.contains("SECRET") && !down.message.contains("test-clef-key"));
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 2);
        for request in requests {
            let body = request.split("\r\n\r\n").nth(1).unwrap_or("");
            assert!(
                body.contains("connection check"),
                "readiness sent no check string: {body}"
            );
            assert!(
                !body.contains("career") && !body.contains("snapshot"),
                "failed readiness leaked career text: {body}"
            );
        }
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
    }

    #[tokio::test]
    async fn laya_readiness_uses_connection_check_only_and_reports_storage_warning() {
        let ready = json!({"model": "laya-1", "answers": {"check": {
            "type": "choice", "choice": "ready", "probabilities": {"ready": 1.0, "not_ready": 0.0}, "confidence": 1.0,
        }}, "usage": {"input_tokens": 12, "output_tokens": 4}});
        let (url, server) = server_replies(vec![(200, ready.to_string())], None).await;
        let check = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_LAYA.into(),
            community_consent_endpoint: Some(url.clone()),
            endpoint: url,
        })
        .await;
        assert_eq!((check.id, check.status), ("laya", "ready"));
        assert!(
            check.message.contains("stor"),
            "community readiness must retain the storage warning: {}",
            check.message
        );
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 1);
        let body = requests[0].split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(
            body.contains("connection check"),
            "readiness sent no check string: {body}"
        );
        assert!(
            !body.contains("career") && !body.contains("snapshot"),
            "readiness leaked career text: {body}"
        );
    }

    #[tokio::test]
    async fn laya_failed_readiness_is_actionable_and_sends_no_career_text() {
        let (url, server) = server_replies(vec![(500, "SECRET server details".into())], None).await;
        let down = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_LAYA.into(),
            community_consent_endpoint: Some(url.clone()),
            endpoint: url,
        })
        .await;
        assert_eq!((down.id, down.status), ("laya", "unavailable"));
        assert!(
            down.message.contains("connectivity"),
            "service failure needs connectivity guidance: {}",
            down.message
        );
        assert!(
            down.message.contains("recheck automatically"),
            "service failure needs automatic-recheck note: {}",
            down.message
        );
        assert!(!down.message.contains("SECRET"));
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 1);
        let body = requests[0].split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(
            body.contains("connection check"),
            "readiness sent no check string: {body}"
        );
        assert!(
            !body.contains("career") && !body.contains("snapshot"),
            "failed readiness leaked career text: {body}"
        );
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn clef_flash_quota_exhausted_reports_daily_reset_without_retries() {
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "test-clef-key").unwrap();
        // Documented Cloudflare signal when the 10,000-Neurons/day free allocation
        // is spent: HTTP 429 with internal code 3036 and
        // a "daily free allocation" message. Per-minute rate limits carry no
        // such marker and stay on the transient path (#49).
        let quota = json!({"success": false, "errors": [{"code": 3036,
            "message": "you have used up your daily free allocation of 10,000 neurons, please upgrade to Cloudflare's Workers Paid plan if you would like to continue usage."}]}).to_string();
        let client = client().unwrap();
        let (url, direct) = server(vec![429], quota.clone(), None).await;
        let url = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
        let (reason, raw) = request(&client, "jev", &url, "test-key", &batch())
            .await
            .unwrap_err();
        assert_eq!(reason, "quota_exhausted");
        assert!(
            raw.is_none(),
            "Provider error bodies must stay out of diagnostics"
        );
        assert_eq!(
            direct.await.unwrap().len(),
            1,
            "a spent daily allocation is not transient: no backoff retries"
        );
        let (url, readiness) = server(vec![429], quota, None).await;
        let url = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
        let check = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
            endpoint: url,
            ..Transport::jev()
        })
        .await;
        assert_eq!((check.id, check.status), ("clef-flash", "unavailable"));
        assert!(
            check.message.contains("daily") && check.message.contains("reset"),
            "quota needs daily-reset copy: {}",
            check.message
        );
        assert!(
            !check.message.contains("Replace it"),
            "quota copy must differ from auth failure: {}",
            check.message
        );
        assert!(
            !check.message.contains("connectivity"),
            "quota copy must differ from transient failure: {}",
            check.message
        );
        let requests = readiness.await.unwrap();
        assert_eq!(requests.len(), 1);
        let body = requests[0].split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(
            body.contains("connection check"),
            "readiness sent no check string: {body}"
        );
        assert!(
            !body.contains("career") && !body.contains("snapshot"),
            "quota readiness leaked career text: {body}"
        );
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
    }

    #[tokio::test]
    async fn laya_run_files_raw_responses_under_laya() {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        let (_sender, receiver) = watch::channel(false);
        let run = evaluate_with_transport(
            &Transport {
                provider: crate::setup::DECISION_PROVIDER_LAYA.into(),
                endpoint: "http://127.0.0.1:9/v1/systemone".into(),
                community_consent_endpoint: Some("http://127.0.0.1:9/v1/systemone".into()),
            },
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        assert_eq!(run.lifecycle, "completed");
        let streams = run
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.stream != "requirement_filter"
                    && diagnostic.stream != "qualification_profile"
            })
            .map(|diagnostic| diagnostic.stream)
            .collect::<Vec<_>>();
        assert!(!streams.is_empty());
        assert!(
            streams.iter().all(|stream| *stream == "laya"),
            "laya streams mislabeled: {streams:?}"
        );
    }

    #[tokio::test]
    async fn cloudflare_quota_does_not_confuse_capacity_auth_or_unrelated_numbers() {
        let client = client().unwrap();
        for (status, body, native, expected, count) in [
            (429, json!({"success": false, "errors": [{"code": 3040, "message": "Capacity temporarily exceeded, please try again."}]}).to_string(), true, "unavailable", 4),
            (429, json!({"success": false, "errors": [{"code": 3040, "message": "request 3036, 4006"}]}).to_string(), true, "unavailable", 4),
            (429, "daily free allocation 3036".into(), true, "unavailable", 4),
            (429, json!({"success": false, "errors": [{"code": 3036}]}).to_string(), false, "unavailable", 4),
            (401, json!({"success": false, "errors": [{"code": 3036}]}).to_string(), true, "invalid_key", 1),
            (429, json!({"success": false, "errors": [{"code": 3036}]}).to_string(), true, "quota_exhausted", 1),
            (429, json!({"success": false, "errors": [{"code": 4006, "message": "You have used up your daily free allocation of 10,000 neurons."}]}).to_string(), true, "quota_exhausted", 1),
        ] {
            let (url, task) = server(vec![status; count], body, None).await;
            let endpoint = if native { format!("{url}/ai/run/@cf/cloudflare/clef-flash") } else { url };
            let (reason, raw) = request(&client, "jev", &endpoint, "test-key", &batch()).await.unwrap_err();
            assert_eq!(reason, expected);
            assert!(raw.is_none());
            assert_eq!(task.await.unwrap().len(), count);
        }
    }

    #[tokio::test]
    async fn cloudflare_oversize_splits_and_retries_without_raw() {
        let client = client().unwrap();
        // HTTP 413 (documented code 3006 "Request too large") is splittable.
        let (url, task) = server(vec![413], json!({"success": false, "errors": [{"code": 3006, "message": "Request is too large"}]}).to_string(), None).await;
        let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
        let (reason, raw) = request(&client, "jev", &endpoint, "test-key", &batch())
            .await
            .unwrap_err();
        assert_eq!(reason, "request_overflow");
        assert!(
            raw.is_none(),
            "Provider error bodies must stay out of diagnostics"
        );
        task.await.unwrap();
        // A Cloudflare context/token/length 400 is splittable too ...
        for body in [
            json!({"success": false, "errors": [{"message": "Input exceeds the maximum context window"}]}).to_string(),
            json!({"success": false, "errors": [{"code": 5004, "message": "Query too long"}]}).to_string(),
        ] {
            let (url, task) = server(vec![400], body, None).await;
            let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
            let (reason, raw) = request(&client, "jev", &endpoint, "test-key", &batch()).await.unwrap_err();
            assert_eq!(reason, "request_overflow");
            assert!(raw.is_none());
            task.await.unwrap();
        }
        // ... while other Cloudflare 400s stay invalid, including code 5007.
        for body in [
            json!({"success": false, "errors": [{"code": 5007, "message": "No such model clef-flash or task"}]}).to_string(),
            json!({"success": false, "errors": [{"code": 3003, "message": "Request is missing headers"}]}).to_string(),
        ] {
            let (url, task) = server(vec![400], body, None).await;
            let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
            let (reason, raw) = request(&client, "jev", &endpoint, "test-key", &batch()).await.unwrap_err();
            assert_eq!(reason, "invalid_request");
            assert!(raw.is_none());
            task.await.unwrap();
        }
        // Splitting recovers: a 413 on the full batch halves the questions.
        // The mock answers from the request content so concurrent halves
        // cannot receive each other's scripted replies.
        let mut two = batch();
        two.questions.insert(
            "r1".into(),
            Question::new(
                json!("Match?"),
                &[("meets", "Evidence"), ("unknown", "No evidence")],
            ),
        );
        let (url, task) = server_dynamic(|sent: Value| {
            let ids = sent["questions"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
            if ids.len() > 1 {
                (413, json!({"success": false, "errors": [{"code": 3006, "message": "Request is too large"}]}).to_string())
            } else {
                (200, json!({"success": true, "result": {"model": "clef-flash",
                    "answers": {&ids[0]: {"type": "choice", "choice": "meets",
                        "probabilities": {"meets": 0.9, "unknown": 0.1}, "confidence": 0.8}},
                    "usage": {}}}).to_string())
            }
        }, 3).await;
        let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
        let merged = decide_batched(&client, "jev", &endpoint, "test-key", &two, None)
            .await
            .unwrap();
        assert_eq!(merged.answers.len(), 2);
        assert!(merged.answers.contains_key("r0") && merged.answers.contains_key("r1"));
        assert_eq!(task.await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn quota_exhausted_run_fails_without_report_and_stays_retryable() {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        let (_sender, receiver) = watch::channel(false);
        let result = evaluate_with_transport(
            &Transport {
                provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
                endpoint: "http://127.0.0.1:9/v1/systemone".into(),
                ..Transport::jev()
            },
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("quota_exhausted".into()),
        )
        .await;
        assert_eq!(result.lifecycle, "failed");
        assert_eq!(result.outcome, "quota_exhausted");
        assert!(result.report.is_none());
        // Frozen inputs survive: retry_evaluation reuses the same posting and
        // snapshots with the current Provider, so the Evaluation stays retryable.
        assert_eq!(result.diagnostics[0].stream, "requirement_filter");
    }

    #[tokio::test]
    async fn cloudflare_native_transport_uses_clef_model_and_validates_result() {
        let client = client().unwrap();
        let mut decision = response();
        decision["model"] = json!("clef-flash");
        let (url, task) = server(
            vec![200],
            json!({"success": true, "errors": [], "result": decision}).to_string(),
            None,
        )
        .await;
        let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
        let result = request(&client, "jev", &endpoint, "test-key", &batch())
            .await
            .unwrap();
        assert_eq!(result.model, "clef-flash");
        let requests = task.await.unwrap();
        let sent: Value =
            serde_json::from_str(requests[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(sent["model"], "clef-flash");
        assert_eq!(sent["state"], "Rust");
        assert_eq!(sent["questions"]["r0"]["type"], "choice");
        let (url, task) = server(
            vec![200],
            json!({"success": true, "result": {"model": "clef-flash", "answers": {}, "usage": {}}})
                .to_string(),
            None,
        )
        .await;
        let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-flash");
        assert_eq!(
            request(&client, "jev", &endpoint, "test-key", &batch())
                .await
                .unwrap_err()
                .0,
            "malformed_output"
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn cloudflare_native_transport_selects_clef_omni_model_per_endpoint() {
        let client = client().unwrap();
        let mut decision = response();
        decision["model"] = json!("clef-omni");
        let (url, task) = server(
            vec![200],
            json!({"success": true, "errors": [], "result": decision}).to_string(),
            None,
        )
        .await;
        let endpoint = format!("{url}/client/v4/accounts/test/ai/run/@cf/cloudflare/clef-omni");
        let result = request(&client, "jev", &endpoint, "test-key", &batch())
            .await
            .unwrap();
        assert_eq!(result.model, "clef-omni");
        let requests = task.await.unwrap();
        let sent: Value =
            serde_json::from_str(requests[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(sent["model"], "clef-omni");
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn jev_billing_failure_suggests_a_manual_switch_without_transient_retries() {
        let _guard = clef_key_lock().lock().unwrap();
        let ready = json!({"model": "jev-1.13.0", "answers": {"check": {
            "type": "choice", "choice": "ready", "probabilities": {"ready": 1.0, "not_ready": 0.0}, "confidence": 1.0,
        }}, "usage": {"input_tokens": 12, "output_tokens": 4}});
        let (url, server) = server_replies(
            vec![
                (402, "SECRET account and billing details".into()),
                (200, ready.to_string()),
            ],
            None,
        )
        .await;
        crate::secrets::set(crate::secrets::JEV, "test-jev-key").unwrap();
        let transport = Transport {
            provider: crate::setup::DECISION_PROVIDER_JEV.into(),
            endpoint: url,
            ..Transport::jev()
        };
        let check = diagnostic_for(&transport).await;
        assert_eq!((check.id, check.status), ("jev", "unavailable"));
        assert!(
            check.message.contains("402"),
            "billing failure hidden: {}",
            check.message
        );
        assert!(
            check.message.contains("billing"),
            "no billing guidance: {}",
            check.message
        );
        assert!(
            check.message.contains("switch"),
            "no manual switch suggestion: {}",
            check.message
        );
        assert!(!check.message.contains("SECRET") && !check.message.contains("test-jev-key"));
        assert_eq!(diagnostic_for(&transport).await.status, "ready");
        assert_eq!(
            server.await.unwrap().len(),
            2,
            "payment failures must not use transient retries"
        );
        crate::secrets::set(crate::secrets::JEV, "").unwrap();
    }

    #[tokio::test]
    async fn fake_billing_failure_fails_the_run_without_a_report() {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        let (_sender, receiver) = watch::channel(false);
        let result = evaluate_with_mode(
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("payment_required".into()),
        )
        .await;
        assert_eq!(result.lifecycle, "failed");
        assert_eq!(result.outcome, "payment_required");
        assert!(result.report.is_none());
    }

    #[tokio::test]
    async fn custom_transport_hits_the_configured_endpoint() {
        let ready = json!({"model": "custom-1", "answers": {"check": {
            "type": "choice", "choice": "ready", "probabilities": {"ready": 1.0, "not_ready": 0.0}, "confidence": 1.0,
        }}, "usage": {"input_tokens": 12, "output_tokens": 4}});
        let (url, server) = server_replies(vec![(200, ready.to_string())], None).await;
        let transport = Transport {
            provider: "custom".into(),
            endpoint: url,
            ..Transport::jev()
        };
        let check = diagnostic_for(&transport).await;
        assert_eq!(check.status, "ready");
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].contains("connection check"));
    }

    #[tokio::test]
    async fn transport_bounds_retries_status_errors_and_response_bytes() {
        let client = client().unwrap();
        for (statuses, expected) in [
            (vec![429, 529, 200], None),
            (vec![429; 4], Some("unavailable")),
            (vec![401], Some("invalid_key")),
            (vec![402], Some("payment_required")),
            (vec![400], Some("invalid_request")),
            (vec![422], Some("invalid_request")),
            (vec![500], Some("unavailable")),
        ] {
            let (url, server) = server(statuses.clone(), response().to_string(), None).await;
            let result = request(&client, "jev", &url, "test-key", &batch()).await;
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
            request(&client, "jev", &url, "key", &batch())
                .await
                .unwrap_err()
                .0,
            "response_overflow"
        );
        task.await.unwrap();
        let (url, task) = server(vec![200], "{bad".into(), None).await;
        let (reason, raw) = request(&client, "jev", &url, "key", &batch())
            .await
            .unwrap_err();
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
            request(
                &short_client,
                "jev",
                &format!("http://{address}"),
                "key",
                &batch()
            )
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

    #[tokio::test]
    // Hold both guards across awaits: serializes process-global env/credentials; dropping them would race tests.
    #[allow(clippy::await_holding_lock)]
    async fn provider_probability_boundaries_keep_uncertain_evidence_unknown() {
        let _environment = crate::tests::engine_env();
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "test-clef-key").unwrap();
        crate::secrets::set(crate::secrets::JEV, "test-jev-key").unwrap();
        // Contract/policy controls, not empirical model calibration.
        for provider in [
            crate::setup::DECISION_PROVIDER_LOCAL,
            crate::setup::DECISION_PROVIDER_LAYA,
            crate::setup::DECISION_PROVIDER_CLEF,
            crate::setup::DECISION_PROVIDER_CLEF_OMNI,
            crate::setup::DECISION_PROVIDER_JEV,
        ] {
            for (choice, probability, confidence, free_status, jev_status) in [
                ("meets", 0.699, 0.95, "unknown", "meets"),
                ("meets", 0.70, 0.70, "meets", "meets"),
                ("meets", 0.90, 0.699, "unknown", "unknown"),
                ("partially_meets", 0.499, 0.95, "unknown", "partially_meets"),
                (
                    "partially_meets",
                    0.50,
                    0.50,
                    "partially_meets",
                    "partially_meets",
                ),
                ("partially_meets", 0.90, 0.499, "unknown", "unknown"),
                ("meets", 0.50, 0.95, "unknown", "meets"),
                ("unknown", 0.95, 0.95, "unknown", "unknown"),
            ] {
                let classification = json!({"model":"boundary-fixture", "answers": {
                    "r0":{"type":"choice","choice":"must_have","confidence":0.95,
                        "probabilities":{"must_have":1.0,"nice_to_have":0.0,"responsibility":0.0,"context":0.0,"not_requirement":0.0}}
                },"usage":{}});
                let mut probabilities = json!({"meets":0.0,"partially_meets":0.0,"misses":0.0,"unknown":0.0,"conflicts":0.0});
                probabilities[choice] = json!(probability);
                if choice == "unknown" {
                    probabilities["meets"] = json!(1.0 - probability);
                } else if choice == "partially_meets" && probability <= 0.50 {
                    // Unique maximum even at the partial boundary, not a binary tie.
                    probabilities["unknown"] = json!(0.30);
                    probabilities["misses"] = json!(1.0 - probability - 0.30);
                } else {
                    probabilities["unknown"] = json!(1.0 - probability);
                }
                let matching = json!({"model":"boundary-fixture", "answers": {
                    "r0_c0":{"type":"choice","choice":choice,"confidence":confidence,"probabilities":probabilities}
                },"usage":{}});
                let wire = |response: Value| {
                    if native_cloudflare_model(provider).is_some() {
                        json!({"success":true,"result":response}).to_string()
                    } else {
                        response.to_string()
                    }
                };
                let (url, server) = server_replies(
                    vec![(200, wire(classification)), (200, wire(matching.clone()))],
                    None,
                )
                .await;
                let route = if let Some(model) = native_cloudflare_model(provider) {
                    format!("/ai/run/@cf/cloudflare/{model}")
                } else {
                    "/v1/systemone".into()
                };
                let transport = Transport {
                    provider: provider.into(),
                    endpoint: format!("{url}{route}"),
                    community_consent_endpoint: Some(format!("{url}{route}")),
                };
                let snapshots = [Snapshot {
                    position: 0,
                    source_path: "cv.md".into(),
                    content: b"Python development".to_vec(),
                    byte_length: 18,
                    modified_unix_ms: None,
                }];
                let (_sender, receiver) = watch::channel(false);
                let result = evaluate_with_transport(
                    &transport,
                    "Requirements:\nPython experience",
                    &snapshots,
                    &BTreeMap::new(),
                    None,
                    receiver,
                    |_| {},
                    None,
                )
                .await;
                assert_eq!(
                    result.lifecycle, "completed",
                    "{provider}: {choice} p={probability} c={confidence}"
                );
                let report = result.report.unwrap();
                let expected = if provider == crate::setup::DECISION_PROVIDER_JEV {
                    jev_status
                } else {
                    free_status
                };
                assert_eq!(
                    report["criteria"][0]["status"], expected,
                    "{provider}: {choice} p={probability} c={confidence}"
                );
                if expected == "unknown" {
                    assert_eq!(report["criteria"][0]["evidence"], json!([]));
                }
                let raw: Value = serde_json::from_slice(
                    &result
                        .diagnostics
                        .iter()
                        .rfind(|d| d.stream == provider_id(provider))
                        .unwrap()
                        .content,
                )
                .unwrap();
                assert_eq!(
                    raw["answers"]["r0_c0"]["confidence"], confidence,
                    "raw confidence must not be rewritten"
                );
                assert_eq!(
                    raw["answers"]["r0_c0"]["probabilities"][choice],
                    probability
                );
                assert_eq!(raw["answers"]["r0_c0"]["choice"], choice);
                server.await.unwrap();
            }
        }
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
        crate::secrets::set(crate::secrets::JEV, "").unwrap();
    }

    #[tokio::test]
    async fn free_saved_source_and_composition_probability_gates_are_independent_of_discovery() {
        use crate::storage::QualificationVerdict::Have;
        for (components, probability, expected) in [
            (false, 0.699, "unknown"),
            (false, 0.70, "meets"),
            (true, 0.699, "partially_meets"),
            (true, 0.70, "meets"),
        ] {
            let posting = "Requirements:\nExperience with Python and AWS";
            let requirements = evaluation::requirements(posting);
            let classified = fake(&evaluation::classification(&requirements), "success").unwrap();
            let remembered = BTreeMap::from([
                ("aws experience".into(), Have),
                ("python programming experience".into(), Have),
            ]);
            let discovery =
                evaluation::matching(&requirements, &classified.answers, &[], &remembered);
            let selected = fake(&discovery, "semantic_memory").unwrap();
            let verification = evaluation::qualification_verification(
                &requirements,
                &classified.answers,
                &remembered,
                &selected.answers,
            );
            let mut verified = fake(&verification, "success").unwrap();
            for (id, answer) in &mut verified.answers {
                answer.choice = if components != id.ends_with("_partial") {
                    "unknown"
                } else {
                    "applies"
                }
                .into();
                answer.confidence = 0.95;
                for (key, p) in &mut answer.probabilities {
                    *p = if key == &answer.choice {
                        if components {
                            1.0
                        } else {
                            probability
                        }
                    } else if components {
                        0.0
                    } else {
                        1.0 - probability
                    };
                }
            }
            let mut replies = vec![
                (200, serde_json::to_string(&classified).unwrap()),
                (200, serde_json::to_string(&selected).unwrap()),
                (200, serde_json::to_string(&verified).unwrap()),
            ];
            if components {
                let mut all = selected.answers;
                all.extend(verified.answers);
                let composition = evaluation::qualification_composition(
                    &requirements,
                    &classified.answers,
                    &remembered,
                    &all,
                );
                let mut composed = fake(&composition, "success").unwrap();
                assert!(!composed.answers.is_empty());
                for answer in composed.answers.values_mut() {
                    answer.confidence = 0.95;
                    for (key, p) in &mut answer.probabilities {
                        *p = if key == &answer.choice {
                            probability
                        } else {
                            1.0 - probability
                        };
                    }
                }
                replies.push((200, serde_json::to_string(&composed).unwrap()));
            }
            let (url, server) = server_replies(replies, None).await;
            let transport = Transport {
                provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
                endpoint: format!("{url}/v1/systemone"),
                ..Transport::jev()
            };
            let (_sender, receiver) = watch::channel(false);
            let result = evaluate_with_transport(
                &transport,
                posting,
                &[],
                &remembered,
                None,
                receiver,
                |_| {},
                None,
            )
            .await;
            assert_eq!(result.lifecycle, "completed");
            assert_eq!(
                result.report.unwrap()["criteria"][0]["status"],
                expected,
                "components={components}, probability={probability}"
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn de_it_native_http_and_fake_providers_preserve_evidence_and_scope() {
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "test-clef-key").unwrap();
        // Scripted contract fixtures, NOT measurements of a model's linguistic accuracy.
        for posting in [
            "Dein Profil:\nErfahrung mit Python\nEnglisch auf muttersprachlichem Niveau",
            "Requisiti:\nEsperienza con Python\nInglese a livello madrelingua",
        ] {
            for provider in [
                crate::setup::DECISION_PROVIDER_CLEF,
                crate::setup::DECISION_PROVIDER_CLEF_OMNI,
                crate::setup::DECISION_PROVIDER_LOCAL,
            ] {
                let snapshots = [Snapshot {
                    position: 0,
                    source_path: "cv.md".into(),
                    content: b"Python development. Professional working proficiency in English."
                        .to_vec(),
                    byte_length: 66,
                    modified_unix_ms: None,
                }];
                let classification = json!({"model":"multilingual-contract-fixture", "answers": {
                    "r0":{"type":"choice","choice":"must_have","confidence":0.95,"probabilities":{"must_have":1.0,"nice_to_have":0.0,"responsibility":0.0,"context":0.0,"not_requirement":0.0}},
                    "r1":{"type":"choice","choice":"must_have","confidence":0.95,"probabilities":{"must_have":1.0,"nice_to_have":0.0,"responsibility":0.0,"context":0.0,"not_requirement":0.0}}
                },"usage":{}});
                let matching = json!({"model":"multilingual-contract-fixture", "answers": {
                    "r0_c0":{"type":"choice","choice":"meets","confidence":0.70,"probabilities":{"meets":0.70,"partially_meets":0.10,"misses":0.0,"unknown":0.20,"conflicts":0.0}},
                    "r1_c0":{"type":"choice","choice":"unknown","confidence":0.95,"probabilities":{"meets":0.0,"partially_meets":0.0,"misses":0.0,"unknown":1.0,"conflicts":0.0}}
                },"usage":{}});
                let wire = |response: Value| {
                    if native_cloudflare_model(provider).is_some() {
                        json!({"success": true, "result": response}).to_string()
                    } else {
                        response.to_string()
                    }
                };
                let (url, server) = server_replies(
                    vec![(200, wire(classification)), (200, wire(matching))],
                    None,
                )
                .await;
                let route = if let Some(model) = native_cloudflare_model(provider) {
                    format!("/ai/run/@cf/cloudflare/{model}")
                } else {
                    "/v1/systemone".into()
                };
                let transport = Transport {
                    provider: provider.into(),
                    endpoint: format!("{url}{route}"),
                    community_consent_endpoint: Some(format!("{url}{route}")),
                };
                let (_sender, receiver) = watch::channel(false);
                let result = evaluate_with_transport(
                    &transport,
                    posting,
                    &snapshots,
                    &BTreeMap::new(),
                    None,
                    receiver,
                    |_| {},
                    None,
                )
                .await;
                assert_eq!(result.lifecycle, "completed", "{provider}: {posting}");
                let report = result.report.unwrap();
                assert!(
                    evaluation::normalize_accepted_report(&report, &["cv.md".into()]).is_some()
                );
                assert_eq!(report["score"], 50);
                assert_eq!(report["criteria"][0]["status"], "meets");
                assert_eq!(report["criteria"][1]["status"], "unknown");
                assert_eq!(report["criteria"][1]["evidence"], json!([]));
                let evidence = &report["criteria"][0]["evidence"][0];
                assert_eq!(evidence["source"], "cv.md");
                assert!(std::str::from_utf8(&snapshots[0].content)
                    .unwrap()
                    .contains(evidence["excerpt"].as_str().unwrap()));
                let sent = server
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|r| {
                        serde_json::from_str::<Value>(r.split("\r\n\r\n").nth(1).unwrap()).unwrap()
                    })
                    .collect::<Vec<_>>();
                assert_eq!(sent.len(), 2);
                assert_eq!(
                    sent[0]["state"]["posting_segments"]["r0"]["text"],
                    report["criteria"][0]["title"]
                );
                assert!(sent.iter().all(|batch| batch["questions"]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(|q| q["criteria"].as_object().unwrap().len() <= 20)));
                assert!(
                    result
                        .diagnostics
                        .iter()
                        .filter(|d| d.stream == provider_id(provider))
                        .count()
                        == 2
                );
                let (_sender, receiver) = watch::channel(false);
                let fake_result = evaluate_with_transport(
                    &transport,
                    posting,
                    &snapshots,
                    &BTreeMap::new(),
                    None,
                    receiver,
                    |_| {},
                    Some("success".into()),
                )
                .await;
                assert_eq!(fake_result.lifecycle, "completed");
                assert!(evaluation::normalize_accepted_report(
                    &fake_result.report.unwrap(),
                    &["cv.md".into()]
                )
                .is_some());
            }
        }
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
    }

    #[tokio::test]
    async fn large_profile_menus_are_short_and_recall_is_logged() {
        let remembered = (0..55)
            .map(|i| {
                (
                    format!("saved skill {i:02}"),
                    crate::storage::QualificationVerdict::Have,
                )
            })
            .collect();
        let requirements = evaluation::requirements("Python experience");
        let classes = fake(&evaluation::classification(&requirements), "success")
            .unwrap()
            .answers;
        let batch = evaluation::matching(&requirements, &classes, &[], &remembered);
        assert!(batch.questions.values().all(|q| q.criteria.len() <= 20));
        let offered = batch
            .questions
            .values()
            .flat_map(|q| q.instructions["memory_ids"].as_array().unwrap())
            .map(|id| id.as_str().unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(offered.len(), 55);
        let (_sender, receiver) = watch::channel(false);
        let result = evaluate_with_transport(
            &Transport::jev(),
            "Python experience",
            &[],
            &remembered,
            None,
            receiver,
            |_| {},
            Some("semantic_memory".into()),
        )
        .await;
        assert_eq!(result.lifecycle, "completed");
        let recall = result
            .diagnostics
            .iter()
            .find(|d| d.stream == "qualification_recall")
            .unwrap();
        let recall: Value = serde_json::from_slice(&recall.content).unwrap();
        assert_eq!(recall.as_array().unwrap().len(), 4);
        assert!(recall
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["options"].as_u64().unwrap() <= 20));
        assert!(recall[0]["choice"].as_str().unwrap().starts_with('m'));
    }

    #[tokio::test]
    async fn provider_token_limit_splits_matching_and_keeps_all_decisions() {
        use crate::storage::QualificationVerdict::PartiallyHave;
        let requirements = evaluation::requirements("Strong English communication skills");
        let classes = fake(&evaluation::classification(&requirements), "success")
            .unwrap()
            .answers;
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"English proficiency".to_vec(),
            byte_length: 19,
            modified_unix_ms: None,
        }];
        let (chunks, _) = evaluation::chunks(&snapshots);
        let remembered = (0..54)
            .map(|index| (format!("saved qualification {index}"), PartiallyHave))
            .collect();
        let batch = evaluation::matching(&requirements, &classes, &chunks, &remembered);
        let ids = batch.questions.keys().cloned().collect::<Vec<_>>();
        assert_eq!(ids.len(), 4);
        // Live Jev's HTTP 400 token-limit envelope, not an option-count rejection.
        // The mock splits by content: multi-question batches overflow, single
        // questions answer, so concurrent arrivals cannot cross replies.
        let limit = json!({"detail": {"error_type": "max_tokens_exceeded"}}).to_string();
        let (url, task) = server_dynamic(
            {
                let batch = batch.clone();
                let limit = limit.clone();
                move |sent: Value| {
                    let ids = sent["questions"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>();
                    if ids.len() > 1 {
                        (400, limit.clone())
                    } else {
                        let sub = scoped_batch(&batch, &ids);
                        let mut response = fake(&sub, "semantic_memory").unwrap();
                        response.usage = BTreeMap::from([
                            ("input_tokens".into(), 10),
                            ("output_tokens".into(), 4),
                        ]);
                        (200, serde_json::to_string(&response).unwrap())
                    }
                }
            },
            7,
        )
        .await;
        let merged = decide_batched(&client().unwrap(), "jev", &url, "test-key", &batch, None)
            .await
            .unwrap();
        let requests = task.await.unwrap();
        assert_eq!(requests.len(), 7);
        assert_eq!(merged.answers.keys().cloned().collect::<Vec<_>>(), ids);
        assert_eq!(merged.usage["input_tokens"], 40);
        assert_eq!(merged.usage["output_tokens"], 16);
        for request in requests {
            let sent: Value =
                serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            let sent_ids = sent["questions"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(
                sent,
                serde_json::to_value(scoped_batch(&batch, &sent_ids)).unwrap()
            );
        }
        let mut answers = merged.answers;
        let verification =
            evaluation::qualification_verification(&requirements, &classes, &remembered, &answers);
        answers.extend(fake(&verification, "semantic_memory").unwrap().answers);
        let report = evaluation::build_report_with_qualifications(
            &requirements,
            &chunks,
            &classes,
            &answers,
            false,
            &remembered,
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            report["criteria"][0]["qualification"]["verdict"],
            "partially_have"
        );
        assert_eq!(report["score"], 50);
        // A single oversized question and unrelated client errors must terminate, not fan out.
        for (status, body, reason) in [
            (400, limit, "request_overflow"),
            (
                400,
                json!({"detail": {"error_type": "invalid_question"}}).to_string(),
                "invalid_request",
            ),
        ] {
            let (url, server) = server(vec![status], body, None).await;
            let sub = scoped_batch(
                &batch,
                &ids[..if reason == "request_overflow" { 1 } else { 2 }],
            );
            let (actual, raw) =
                decide_batched(&client().unwrap(), "jev", &url, "test-key", &sub, None)
                    .await
                    .unwrap_err();
            assert_eq!(actual, reason);
            assert!(
                raw.is_none(),
                "Provider error bodies must stay out of diagnostics"
            );
            assert_eq!(server.await.unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn live_recall_pattern_survives_transport_verification_composition_and_report_acceptance()
    {
        use crate::storage::QualificationVerdict::Have;
        let requirements = evaluation::requirements("Experience with Python and AWS");
        let classes = fake(&evaluation::classification(&requirements), "success")
            .unwrap()
            .answers;
        let remembered = BTreeMap::from([
            ("aws experience".into(), Have),
            ("python programming experience".into(), Have),
        ]);
        let discovery = evaluation::matching(&requirements, &classes, &[], &remembered);
        let mut selected = fake(&discovery, "semantic_memory").unwrap();
        selected.answers.get_mut("r0_memory0").unwrap().confidence = 0.50;
        let selected_wire = serde_json::to_string(&selected).unwrap();
        let verification = evaluation::qualification_verification(
            &requirements,
            &classes,
            &remembered,
            &selected.answers,
        );
        let mut verified = fake(&verification, "success").unwrap();
        for (id, a) in &mut verified.answers {
            // Captured live pattern: neither source alone covers Python AND AWS;
            // each supports a component. The selector's confidence is not evidence.
            a.choice = if id.ends_with("_partial") {
                "applies"
            } else {
                "unknown"
            }
            .into();
            a.confidence = 0.95;
            for (key, p) in &mut a.probabilities {
                *p = if key == &a.choice { 1.0 } else { 0.0 };
            }
        }
        let verified_wire = serde_json::to_string(&verified).unwrap();
        let mut all = selected.answers;
        all.extend(verified.answers);
        let composition =
            evaluation::qualification_composition(&requirements, &classes, &remembered, &all);
        let composed = fake(&composition, "success").unwrap();
        let (url, server) = server_replies(
            vec![
                (200, selected_wire),
                (200, verified_wire),
                (200, serde_json::to_string(&composed).unwrap()),
            ],
            None,
        )
        .await;
        let client = client().unwrap();
        let mut answers = decide_batched(&client, "jev", &url, "test-key", &discovery, None)
            .await
            .unwrap()
            .answers;
        let verification =
            evaluation::qualification_verification(&requirements, &classes, &remembered, &answers);
        answers.extend(
            decide_batched(&client, "jev", &url, "test-key", &verification, None)
                .await
                .unwrap()
                .answers,
        );
        let composition =
            evaluation::qualification_composition(&requirements, &classes, &remembered, &answers);
        answers.extend(
            decide_batched(&client, "jev", &url, "test-key", &composition, None)
                .await
                .unwrap()
                .answers,
        );
        let sent = server
            .await
            .unwrap()
            .into_iter()
            .map(|r| serde_json::from_str::<Value>(r.split("\r\n\r\n").nth(1).unwrap()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(sent.len(), 3);
        assert_eq!(
            sent[1]["state"]["saved_qualifications"]["m0"]["statement"],
            "aws experience"
        );
        assert!(sent[1]["state"]["saved_qualifications"]["m0"]
            .get("verdict")
            .is_none());
        assert!(
            sent[1]["questions"]["r0_memory0_m0"]["instructions"]["question"]
                .as_str()
                .unwrap()
                .contains("state.saved_qualifications.m0.statement")
        );
        assert_eq!(
            sent[2]["questions"]["r0_memory_resolve"]["instructions"]["memory_ids"],
            json!(["m0", "m1"])
        );
        let report = evaluation::build_report_with_qualifications(
            &requirements,
            &[],
            &classes,
            &answers,
            false,
            &remembered,
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(report["criteria"][0]["status"], "meets");
        assert_eq!(
            report["criteria"][0]["qualification"]["supportingQualifications"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(evaluation::normalize_accepted_report(&report, &[]).is_some());
        assert_eq!(report["score"], 100);
    }

    #[test]
    fn extra_envelope_fields_and_rounding_drift_do_not_reject_valid_decisions() {
        let mut value = response();
        value["id"] = json!("resp_1");
        value["answers"]["r0"]["reasoning"] = json!("extra forward-compat field");
        value["answers"]["r0"]["probabilities"] = json!({"meets": 0.66, "unknown": 0.33});
        assert!(validate(&serde_json::to_vec(&value).unwrap(), &batch()).is_ok());
    }

    #[test]
    fn rounded_probabilities_support_full_saved_qualification_groups() {
        let requirements = evaluation::requirements("Strong English communication skills");
        let classes = fake(&evaluation::classification(&requirements), "success")
            .unwrap()
            .answers;
        let remembered = (0..32)
            .map(|index| {
                (
                    format!("saved qualification {index}"),
                    crate::storage::QualificationVerdict::Have,
                )
            })
            .collect();
        let batch = evaluation::matching(&requirements, &classes, &[], &remembered);
        let mut response = fake(&batch, "semantic_memory").unwrap();
        // Small non-selected probabilities can all round to zero even in short menus.
        response
            .answers
            .get_mut("r0_memory0")
            .unwrap()
            .probabilities
            .insert("m0".into(), 0.90);
        assert!(validate(&serde_json::to_vec(&response).unwrap(), &batch).is_ok());
        response
            .answers
            .get_mut("r0_memory0")
            .unwrap()
            .probabilities
            .insert("m0".into(), 0.50);
        assert!(validate(&serde_json::to_vec(&response).unwrap(), &batch).is_err());
    }

    #[tokio::test]
    async fn large_saved_profiles_split_by_bytes_without_dropping_statements() {
        let requirements = evaluation::requirements("Strong English communication skills");
        let classes = fake(&evaluation::classification(&requirements), "success")
            .unwrap()
            .answers;
        let remembered = (0..320)
            .map(|index| {
                (
                    format!("saved qualification {index} {}", "word ".repeat(1590)),
                    crate::storage::QualificationVerdict::PartiallyHave,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let batch = evaluation::matching(&requirements, &classes, &[], &remembered);
        assert!(batch.questions.len() < MAX_QUESTIONS_PER_REQUEST);
        assert!(serde_json::to_vec(&batch).unwrap().len() > MAX_REQUEST);
        let batches = request_batches(&batch, request_budget("jev")).unwrap();
        assert!(batches.len() > 1);
        let mut sent = BTreeSet::new();
        for sub in &batches {
            assert!(sub.questions.len() <= MAX_QUESTIONS_PER_REQUEST);
            assert!(serde_json::to_vec(sub).unwrap().len() <= MAX_REQUEST);
            let referenced = sub
                .questions
                .values()
                .flat_map(|q| q.instructions["memory_ids"].as_array().unwrap())
                .map(|id| id.as_str().unwrap().to_owned())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                sub.state["saved_qualifications"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .cloned()
                    .collect::<BTreeSet<_>>(),
                referenced
            );
            sent.extend(referenced);
        }
        assert_eq!(sent.len(), remembered.len());
        let merged = decide_batched(
            &client().unwrap(),
            "jev",
            ENDPOINT,
            "",
            &batch,
            Some("semantic_memory"),
        )
        .await
        .unwrap();
        assert_eq!(merged.answers.len(), batch.questions.len());
        let mut answers = merged.answers;
        let verification =
            evaluation::qualification_verification(&requirements, &classes, &remembered, &answers);
        answers.extend(
            decide_batched(
                &client().unwrap(),
                "jev",
                ENDPOINT,
                "",
                &verification,
                Some("semantic_memory"),
            )
            .await
            .unwrap()
            .answers,
        );
        let report = evaluation::build_report_with_qualifications(
            &requirements,
            &[],
            &classes,
            &answers,
            false,
            &remembered,
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            report["criteria"][0]["qualification"]["verdict"],
            "partially_have"
        );
        assert_eq!(report["score"], 50);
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
        let merged = decide_batched(&client, "jev", ENDPOINT, "", &batch, Some("success"))
            .await
            .unwrap();
        assert_eq!(merged.answers.len(), MAX_QUESTIONS_PER_REQUEST + 10);
        assert_eq!(merged.model, "fake-jev");
    }

    #[tokio::test]
    // Hold across awaits: serializes the process-global clef key; dropping it would race parallel tests.
    #[allow(clippy::await_holding_lock)]
    async fn raw_diagnostics_file_under_the_active_provider() {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        let provider_streams = |result: &RunOutput| {
            result
                .diagnostics
                .iter()
                .filter(|diagnostic| {
                    diagnostic.stream != "requirement_filter"
                        && diagnostic.stream != "qualification_profile"
                })
                .map(|diagnostic| diagnostic.stream)
                .collect::<Vec<_>>()
        };
        // The default Provider keeps its return stream byte-identical.
        let (_sender, receiver) = watch::channel(false);
        let jev = evaluate_with_transport(
            &Transport::jev(),
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        assert_eq!(jev.lifecycle, "completed");
        let streams = provider_streams(&jev);
        assert!(!streams.is_empty());
        assert!(streams.iter().all(|stream| *stream == "gemini"));
        // The free-tier hosted Provider files raw responses under its own slot.
        let (_sender, receiver) = watch::channel(false);
        let clef = evaluate_with_transport(
            &Transport {
                provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
                endpoint: "http://127.0.0.1:9/v1/systemone".into(),
                ..Transport::jev()
            },
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        assert_eq!(clef.lifecycle, "completed");
        let streams = provider_streams(&clef);
        assert!(!streams.is_empty());
        assert!(
            streams.iter().all(|stream| *stream == "clef-flash"),
            "clef streams mislabeled: {streams:?}"
        );
        // A malformed provider body is preserved as raw bytes under the same slot.
        // Guard held across the awaits below: see the allow on this fn.
        let _guard = clef_key_lock().lock().unwrap();
        crate::secrets::set(crate::secrets::CLEF, "test-clef-key").unwrap();
        let (url, server) = server(vec![200], "{bad".into(), None).await;
        let (_sender, receiver) = watch::channel(false);
        let failed = evaluate_with_transport(
            &Transport {
                provider: crate::setup::DECISION_PROVIDER_CLEF.into(),
                endpoint: url,
                ..Transport::jev()
            },
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            None,
        )
        .await;
        assert_eq!(failed.lifecycle, "failed");
        let raw = failed
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.stream == "clef-flash")
            .expect("clef raw response missing");
        assert_eq!(raw.content, b"{bad");
        server.await.unwrap();
        crate::secrets::set(crate::secrets::CLEF, "").unwrap();
    }

    #[tokio::test]
    async fn filters_before_jev_and_retains_readable_decisions_on_failure() {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        let posting = "Benefits:\nCompetitive salary\nRequirements:\nRust systems\nRust systems.";
        let (_sender, receiver) = watch::channel(false);
        let mut events = Vec::new();
        let result = evaluate_with_mode(
            posting,
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |event| events.push(event),
            Some("success".into()),
        )
        .await;
        assert_eq!(result.lifecycle, "completed");
        let report = result.report.unwrap();
        assert_eq!(report["criteria"].as_array().unwrap().len(), 1);
        assert_eq!(report["score"], 100);
        assert!(matches!(
            &events[1].detail,
            RunEventDetail::RequirementsFiltered { .. }
        ));
        let filter: Value = serde_json::from_slice(&result.diagnostics[0].content).unwrap();
        assert_eq!(
            filter["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i["included"] == true)
                .count(),
            1
        );
        // Classification request IDs in the saved provider response prove exclusions never reached Jev.
        let classes: Value = serde_json::from_slice(&result.diagnostics[1].content).unwrap();
        assert_eq!(classes["answers"].as_object().unwrap().len(), 1);
        assert!(classes["answers"].get("r0").is_none());
        let (_sender, receiver) = watch::channel(false);
        let failed = evaluate_with_mode(
            posting,
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("failure".into()),
        )
        .await;
        assert_eq!(failed.lifecycle, "failed");
        assert_eq!(failed.diagnostics[0].stream, "requirement_filter");
        let (_sender, receiver) = watch::channel(false);
        let empty = evaluate_with_mode(
            "Benefits:\nFree lunch",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("failure".into()),
        )
        .await;
        assert_eq!(empty.resolved_model.as_deref(), Some("not_called"));
        assert_eq!(
            empty.report.unwrap()["recommendation"],
            "Insufficient evidence"
        );
    }

    #[tokio::test]
    async fn v2_recruiting_hook_never_reaches_classification_or_scoring() {
        let hook = "Du hast schon mal etwas mit KI gebaut, das danach wirklich jemand benutzt hat, und willst nicht wieder ein Praktikum, in dem du Folien formatierst?";
        let qualification = "Du hast schon etwas gebaut, das funktioniert hat.";
        let posting = format!("{hook}\nQualifikation\nWas du mitbringst\n{qualification}\nZeig es uns, das zählt mehr als jede Note.");
        let (_sender, receiver) = watch::channel(false);
        // Even a provider calling everything must_have cannot restore locally excluded text.
        let result = evaluate_with_mode(
            &posting,
            &[],
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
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
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Rust".to_vec(),
            byte_length: 4,
            modified_unix_ms: None,
        }];
        let (_sender, receiver) = watch::channel(false);
        // Remembering a duty must not resurrect it as a Criterion.
        let remembered = BTreeMap::from([("build rust services".into(), Have)]);
        let result = evaluate_with_mode(
            posting,
            &snapshots,
            &remembered,
            None,
            receiver,
            |_| {},
            Some("classification_mix".into()),
        )
        .await;
        assert_eq!(result.lifecycle, "completed");
        let matching: Value =
            serde_json::from_slice(&result.diagnostics.last().unwrap().content).unwrap();
        assert_eq!(
            matching["answers"]
                .as_object()
                .unwrap()
                .keys()
                .filter(|id| id.contains("_c"))
                .count(),
            2
        );
        let report = result.report.unwrap();
        assert!(matching["answers"].get("r0_c0").is_none());
        assert!(matching["answers"].get("r1_c0").is_some());
        assert!(matching["answers"].get("r2_c0").is_some());
        assert_eq!(report["criteria"].as_array().unwrap().len(), 2);
        assert_eq!(
            report["uncertainty"],
            json!(["Du bist fit in Rust", "Rust wäre ein Plus"])
        );
        assert_eq!(report["criteria"][0]["weight"], 75);
        assert_eq!(report["criteria"][1]["weight"], 25);
        let corrected = evaluation::recalculate_report(
            &report,
            &[
                evaluation::Confirmation {
                    criterion_index: 0,
                    verdict: Have,
                },
                evaluation::Confirmation {
                    criterion_index: 1,
                    verdict: HaveNot,
                },
            ],
            &["cv.md".into()],
        )
        .unwrap();
        assert_eq!(corrected["score"], 75);
        assert_eq!(corrected["criteria"][0]["status"], "meets");
        assert_eq!(corrected["criteria"][1]["status"], "misses");
        assert_eq!(
            corrected["criteria"][0]["qualification"]["source"],
            "confirmed_by_you"
        );
        assert_eq!(corrected["actions"], json!([]));
        assert_eq!(report["score"], 0);
    }

    #[tokio::test]
    async fn exact_qualifications_keep_precedence_and_memory_never_changes_classification_or_filter(
    ) {
        use crate::storage::QualificationVerdict::{Have, HaveNot};
        let remembered =
            BTreeMap::from([("german b2".into(), Have), ("rust systems".into(), HaveNot)]);
        let posting = "Requirements:\nGerman B2\nRust systems\nBenefits:\nFree lunch";
        let (_sender, receiver) = watch::channel(false);
        let original = evaluate_with_mode(
            posting,
            &[],
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        let (_sender, receiver) = watch::channel(false);
        let resolved = evaluate_with_mode(
            posting,
            &[],
            &remembered,
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        assert_eq!(resolved.lifecycle, "completed");
        let report = resolved.report.unwrap();
        assert_eq!(report["criteria"][0]["status"], "meets");
        assert_eq!(report["criteria"][1]["status"], "misses");
        assert_eq!(
            report["criteria"][0]["qualification"]["source"],
            "remembered"
        );
        assert_eq!(report["score"], 50);
        // Any added matching decisions follow the unchanged classification/filter diagnostics.
        for (before, after) in original.diagnostics.iter().zip(&resolved.diagnostics) {
            assert_eq!(before.stream, after.stream);
            assert_eq!(before.content, after.content);
        }
        let (_sender, receiver) = watch::channel(false);
        let suggested = evaluate_with_mode(
            "Requirements:\nGerman B2 certification",
            &[],
            &remembered,
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        let report = suggested.report.unwrap();
        assert_eq!(report["criteria"][0]["suggestion"]["verdict"], "have");
        assert_eq!(report["criteria"][0]["status"], "unknown");
        assert_eq!(report["score"], 0);
        let (_sender, receiver) = watch::channel(false);
        let plain = evaluate_with_mode(
            "Requirements:\nGerman B2 certification",
            &[],
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            Some("success".into()),
        )
        .await;
        assert_eq!(suggested.diagnostics.len(), plain.diagnostics.len() + 2);
        for (before, after) in plain.diagnostics.iter().zip(&suggested.diagnostics) {
            assert_eq!(before.stream, after.stream);
            assert_eq!(before.content, after.content);
        }
    }

    #[tokio::test]
    async fn semantic_corrections_reach_matching_and_saved_reports() {
        use crate::storage::QualificationVerdict::{Have, HaveNot, PartiallyHave};
        let statement = "professional working proficiency in english";
        for (verdict, status, score) in [
            (Have, "meets", 100),
            (PartiallyHave, "partially_meets", 50),
            (HaveNot, "misses", 0),
        ] {
            let remembered = BTreeMap::from([(statement.into(), verdict)]);
            let (_sender, receiver) = watch::channel(false);
            let result = evaluate_with_mode(
                "Requirements:\nStrong English communication skills",
                &[],
                &remembered,
                None,
                receiver,
                |_| {},
                Some("semantic_memory".into()),
            )
            .await;
            assert_eq!(result.lifecycle, "completed");
            let report = result.report.unwrap();
            assert_eq!(report["criteria"][0]["status"], status);
            assert_eq!(
                report["criteria"][0]["qualification"]["statement"],
                statement
            );
            assert_eq!(
                report["criteria"][0]["qualification"]["verdict"],
                json!(verdict)
            );
            assert_eq!(
                report["criteria"][0]["qualification"]["matchKind"],
                "semantic"
            );
            assert_eq!(report["score"], score);
            let matching: Value = serde_json::from_slice(
                &result
                    .diagnostics
                    .iter()
                    .find(|d| {
                        d.stream == "gemini"
                            && serde_json::from_slice::<Value>(&d.content).unwrap()["answers"]
                                .get("r0_memory0")
                                .is_some()
                    })
                    .unwrap()
                    .content,
            )
            .unwrap();
            assert_eq!(matching["answers"]["r0_memory0"]["choice"], "m0");
            let profile: Value = serde_json::from_slice(
                &result
                    .diagnostics
                    .iter()
                    .find(|d| d.stream == "qualification_profile")
                    .unwrap()
                    .content,
            )
            .unwrap();
            assert_eq!(profile["m0"]["statement"], statement);
            assert_eq!(profile["m0"]["verdict"], json!(verdict));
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
                assert_eq!(result.diagnostics.len(), 3);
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

    #[tokio::test]
    #[ignore = "requires a real local SystemOne server; see docs/local-sidecar.md"]
    async fn real_local_sidecar_accepts_evaluation() {
        let endpoint = std::env::var("JOBFINDER_LOCAL_TEST_ENDPOINT").unwrap();
        let transport = Transport::from_config(&local_config(&endpoint));
        let readiness = diagnostic_for(&transport).await;
        assert_eq!(readiness.status, "ready", "{}", readiness.message);
        let (_sender, receiver) = watch::channel(false);
        let result = evaluate_with_transport(
            &transport,
            "Required: Rust programming experience.",
            &[Snapshot {
                position: 0,
                source_path: "cv.md".into(),
                content: b"I have five years of Rust programming experience.".to_vec(),
                byte_length: 49,
                modified_unix_ms: None,
            }],
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            None,
        )
        .await;
        assert_eq!(result.lifecycle, "completed", "{:?}", result.outcome);
        assert!(result.report.is_some());
        let expected_model = std::env::var("JOBFINDER_LOCAL_TEST_MODEL").unwrap();
        assert_eq!(
            result.resolved_model.as_deref(),
            Some(expected_model.as_str())
        );
        assert!(result.diagnostics.iter().any(|d| d.stream == "local"));
        println!(
            "real local Evaluation: model={:?}, lifecycle={}, report={:?}",
            result.resolved_model, result.lifecycle, result.report
        );
    }

    fn local_config(endpoint: &str) -> crate::setup::Config {
        crate::setup::Config {
            schema_version: 2,
            repository: String::new(),
            working_directory: String::new(),
            career_material_paths: Vec::new(),
            english_primary_cv_path: None,
            german_primary_cv_path: None,
            prepared_paragraphs_path: None,
            primary_cvs_configured: false,
            db_host: "127.0.0.1".into(),
            db_port: 5432,
            db_name: String::new(),
            db_user: String::new(),
            password_env: String::new(),
            decision_provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
            decision_endpoint: endpoint.into(),
            community_consent_endpoint: None,
            document_generator: crate::setup::default_document_generator(),
        }
    }

    #[test]
    fn local_transport_resolves_localhost_default_and_rejects_off_device_endpoints() {
        for endpoint in ["local", ""] {
            let transport = Transport::from_config(&local_config(endpoint));
            assert_eq!(
                transport.endpoint,
                crate::setup::DECISION_ENDPOINT_LOCAL,
                "local shorthand must resolve to the localhost sidecar default, not the hosted path"
            );
            assert!(transport.validated().is_ok());
        }
        for endpoint in [
            "http://127.0.0.1:8080/v1/systemone",
            "http://localhost:8080/v1/systemone",
            "http://[::1]:8080/v1/systemone",
        ] {
            let transport = Transport::from_config(&local_config(endpoint));
            assert_eq!(transport.endpoint, endpoint);
            assert!(
                transport.validated().is_ok(),
                "loopback rejected: {endpoint}"
            );
        }
        for endpoint in [
            "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/v1/systemone",
            "http://192.168.1.5:8080/v1/systemone",
            "http://example.com/v1/systemone",
        ] {
            let transport = Transport {
                provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
                endpoint: endpoint.into(),
                ..Transport::jev()
            };
            assert!(
                transport.validated().is_err(),
                "off-device accepted: {endpoint}"
            );
        }
    }

    #[tokio::test]
    async fn local_connection_refused_guides_user_to_start_sidecar() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        drop(listener);
        let check = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
            endpoint,
            ..Transport::jev()
        })
        .await;
        assert_eq!((check.id, check.status), ("local", "unavailable"));
        assert!(check.message.contains("Start llama-server"));
        assert!(check.message.contains("http://127.0.0.1:8080/v1/systemone"));
        assert!(check.message.contains("Check saved settings"));
    }

    #[tokio::test]
    async fn local_readiness_reports_local_privacy_after_connection_check_only() {
        let ready = json!({"model": "Julia-1-local", "answers": {"check": {
            "type": "choice", "choice": "ready", "probabilities": {"ready": 1.0, "not_ready": 0.0}, "confidence": 1.0,
        }}, "usage": {"input_tokens": 12, "output_tokens": 4}});
        let (url, server) = server_replies(vec![(200, ready.to_string())], None).await;
        let check = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
            endpoint: url,
            ..Transport::jev()
        })
        .await;
        assert_eq!((check.id, check.status), ("local", "ready"));
        assert!(
            check.message.contains("stay on this device")
                || check.message.contains("leaves the machine"),
            "local-only privacy hidden: {}",
            check.message
        );
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 1);
        let body = requests[0].split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(
            body.contains("connection check"),
            "readiness sent no check string: {body}"
        );
        assert!(
            !body.contains("career") && !body.contains("snapshot"),
            "readiness leaked career text: {body}"
        );
        // Off-device endpoints fail closed before any byte is sent.
        let blocked = diagnostic_for(&Transport {
            provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
            endpoint: "http://192.168.1.5:8080/v1/systemone".into(),
            ..Transport::jev()
        })
        .await;
        assert_ne!(blocked.status, "ready");
        assert!(!blocked.message.contains("192.168"));
    }

    #[tokio::test]
    async fn gemini_limit_rejection_splits_the_batch_before_failing() {
        let mut two = batch();
        two.questions.insert(
            "r1".into(),
            Question::new(
                json!("Match again?"),
                &[("meets", "Evidence"), ("unknown", "No evidence")],
            ),
        );
        let limit = json!({"error": {"code": 400, "message": "Request contains 2 questions, which exceeds the maximum of 32."}}).to_string();
        let (url, server) = server_replies(vec![(400, limit.clone()), (400, limit)], None).await;
        let (reason, raw) = decide_batched(
            &client().unwrap(),
            crate::provider::DECISION_PROVIDER_GEMINI,
            &url,
            "test-key",
            &two,
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(reason, "request_overflow");
        assert!(
            raw.is_none(),
            "Provider error bodies must stay out of diagnostics"
        );
        let requests = server.await.unwrap();
        assert_eq!(
            requests.len(),
            2,
            "a limit rejection must retry as smaller batches"
        );
        let body: Value =
            serde_json::from_str(requests[1].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body["questions"].as_object().unwrap().len(),
            1,
            "the retry must halve the rejected batch"
        );
    }

    #[tokio::test]
    async fn gemini_server_errors_are_retried_before_failing() {
        let (url, server) = server_replies(
            vec![(500, "{}".into()), (200, response().to_string())],
            None,
        )
        .await;
        let result = request(
            &client().unwrap(),
            crate::provider::DECISION_PROVIDER_GEMINI,
            &url,
            "test-key",
            &batch(),
        )
        .await;
        assert!(
            result.is_ok(),
            "a transient server error must not fail the Run"
        );
        assert_eq!(
            server.await.unwrap().len(),
            2,
            "a 5xx must be retried once before giving up"
        );
    }

    /// Loopback HTTP contract fixture for both real wire adapters, not inference.
    pub(crate) async fn provider_contract_fixture(
        model: &'static str,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            loop {
                let accepted =
                    tokio::time::timeout(Duration::from_secs(1), listener.accept()).await;
                let (mut socket, _) = match accepted {
                    Ok(Ok(pair)) => pair,
                    _ => break,
                };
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
                let text = String::from_utf8(bytes).unwrap();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
                let batch: Value = serde_json::from_str(body).unwrap();
                let answers: serde_json::Map<String, Value> = batch["questions"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(id, question)| {
                        let criteria: Vec<String> = question["criteria"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .cloned()
                            .collect();
                        let choice = [
                            "ready",
                            "must_have",
                            "meets",
                            "covered",
                            "applies",
                            "equivalent",
                            "unknown",
                        ]
                        .into_iter()
                        .find(|want| criteria.contains(&want.to_string()))
                        .map(str::to_string)
                        .unwrap_or_else(|| criteria.iter().min().unwrap().clone());
                        let probabilities: serde_json::Map<String, Value> = criteria
                            .iter()
                            .map(|key| (key.clone(), json!(if key == &choice { 1.0 } else { 0.0 })))
                            .collect();
                        (
                            id.clone(),
                            json!({"type": "choice", "choice": choice,
                                "probabilities": probabilities, "confidence": 1.0}),
                        )
                    })
                    .collect();
                requests.push(text);
                let decision = json!({"model": model, "answers": answers,
                    "usage": {"input_tokens": 12, "output_tokens": 4}});
                let response =
                    if matches!(batch["model"].as_str(), Some("clef-flash" | "clef-omni")) {
                        json!({"success": true, "result": decision})
                    } else {
                        decision
                    }
                    .to_string();
                let header = format!(
                    "HTTP/1.1 200 Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.len()
                );
                socket.write_all(header.as_bytes()).await.unwrap();
                let _ = socket.write_all(response.as_bytes()).await;
            }
            requests
        });
        (format!("http://{address}/v1/systemone"), task)
    }

    #[tokio::test]
    async fn local_contract_fixture_stamps_returned_identity_and_never_leaves_loopback() {
        for model in ["Julia-1-local", "Kev-0.8B-Q8_0"] {
            check_local_contract_fixture(model).await;
        }
    }

    async fn check_local_contract_fixture(model: &'static str) {
        let snapshots = [Snapshot {
            position: 0,
            source_path: "cv.md".into(),
            content: b"Built Rust systems".to_vec(),
            byte_length: 18,
            modified_unix_ms: None,
        }];
        let (url, server) = provider_contract_fixture(model).await;
        let transport = Transport::from_config(&local_config(&url));
        assert_eq!(diagnostic_for(&transport).await.status, "ready");
        let (_sender, receiver) = watch::channel(false);
        let result = evaluate_with_transport(
            &Transport {
                provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
                endpoint: url,
                ..Transport::jev()
            },
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            None,
        )
        .await;
        assert_eq!(result.lifecycle, "completed");
        assert!(result.report.is_some());
        assert_eq!(result.resolved_model.as_deref(), Some(model));
        let streams = result
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.stream != "requirement_filter"
                    && diagnostic.stream != "qualification_profile"
            })
            .map(|diagnostic| diagnostic.stream)
            .collect::<Vec<_>>();
        assert!(!streams.is_empty());
        assert!(
            streams.iter().all(|stream| *stream == "local"),
            "local streams mislabeled: {streams:?}"
        );
        let requests = server.await.unwrap();
        assert!(!requests.is_empty(), "sidecar received no batches");
        assert!(requests
            .iter()
            .all(|request| request.starts_with("POST /v1/systemone ")));
        // An off-device endpoint fails before any batch is sent.
        let (_sender, receiver) = watch::channel(false);
        let blocked = evaluate_with_transport(
            &Transport {
                provider: crate::setup::DECISION_PROVIDER_LOCAL.into(),
                endpoint: "http://192.168.1.5:8080/v1/systemone".into(),
                ..Transport::jev()
            },
            "Rust systems",
            &snapshots,
            &BTreeMap::new(),
            None,
            receiver,
            |_| {},
            None,
        )
        .await;
        assert_eq!(blocked.lifecycle, "failed");
        assert!(
            blocked
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.stream == "requirement_filter"),
            "off-device endpoint sent batches before failing"
        );
    }
}
