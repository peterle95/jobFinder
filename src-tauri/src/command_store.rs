//! Command-layer routing. Session data never reaches PostgreSQL or the filesystem.
use crate::{
    evaluation,
    setup::Store,
    storage::{self, *},
};
use std::{collections::HashMap, sync::Mutex};

#[derive(Default)]
pub struct Session(Mutex<SessionData>);

#[derive(Default)]
struct SessionData {
    evaluations: HashMap<String, Evaluation>,
    // Keep every sealed report, even though load returns the current report.
    reports: HashMap<String, serde_json::Value>,
}

fn error(code: &'static str, message: &'static str) -> StorageError {
    StorageError { code, message }
}

pub fn is_session_id(id: &str) -> bool {
    id.starts_with("session-")
}

fn session_id() -> Result<String, StorageError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        error(
            "unavailable",
            "Could not allocate a session identifier. Retry the Evaluation.",
        )
    })?;
    Ok(format!("session-{:032x}", u128::from_le_bytes(bytes)))
}

fn timestamp() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339()
}

impl Session {
    pub fn discard(&self) {
        *self.0.lock().unwrap() = SessionData::default();
    }
}

pub enum CommandStore<'a> {
    Postgres(sqlx::PgPool),
    Session(&'a Session),
}

impl<'a> CommandStore<'a> {
    pub async fn resolve(store: &Store, session: &'a Session) -> Result<Self, StorageError> {
        let config = store.load().config.ok_or(error(
            "configuration",
            "Save a valid source boundary in Settings before evaluating.",
        ))?;
        match storage::connect(&config).await {
            Ok(pool) => {
                session.discard();
                Ok(Self::Postgres(pool))
            }
            Err(e) if matches!(e.code, "missing" | "unavailable" | "invalid") => {
                Ok(Self::Session(session))
            }
            Err(e) => Err(e),
        }
    }

    pub async fn close(self) {
        if let Self::Postgres(pool) = self {
            pool.close().await;
        }
    }

    pub async fn create(
        &self,
        request: CreateEvaluationRequest,
    ) -> Result<Evaluation, StorageError> {
        if let Self::Postgres(pool) = self {
            return storage::create_evaluation(pool, request).await;
        }
        storage::validate_create(&request)?;
        let evaluation = Evaluation {
            id: session_id()?,
            posting: request.posting,
            lifecycle: "submitted".into(),
            accepted_report: None,
            report_run_id: None,
            created_at: timestamp(),
            snapshots: request
                .snapshots
                .into_iter()
                .enumerate()
                .map(|(position, s)| Snapshot {
                    position: position as i32,
                    source_path: s.source_path,
                    byte_length: s.content.len() as i64,
                    content: s.content,
                    modified_unix_ms: s.modified_unix_ms.map(|n| n as i64),
                })
                .collect(),
            runs: vec![],
            documents: vec![],
        };
        let Self::Session(session) = self else {
            unreachable!()
        };
        session
            .0
            .lock()
            .unwrap()
            .evaluations
            .insert(evaluation.id.clone(), evaluation.clone());
        Ok(evaluation)
    }

    pub async fn load(&self, id: &str) -> Result<Evaluation, StorageError> {
        match self {
            Self::Postgres(pool) if !is_session_id(id) => {
                storage::load_evaluation(pool, id).await
            }
            Self::Session(session) => session
                .0
                .lock()
                .unwrap()
                .evaluations
                .get(id)
                .cloned()
                .ok_or_else(expired),
            _ => Err(expired()),
        }
    }

    pub async fn list(&self, search: &str) -> Result<Vec<EvaluationHistory>, StorageError> {
        match self {
            Self::Postgres(pool) => storage::list_evaluations(pool, search).await,
            Self::Session(_) => Ok(vec![]),
        }
    }

    pub async fn remembered(&self) -> Result<Vec<RememberedQualification>, StorageError> {
        match self {
            Self::Postgres(pool) => storage::list_remembered_qualifications(pool).await,
            Self::Session(_) => Ok(vec![]),
        }
    }

    pub async fn append(
        &self,
        request: PersistRunRequest,
        outcome: Option<(&str, Option<serde_json::Value>)>,
    ) -> Result<Run, StorageError> {
        match self {
            Self::Postgres(pool) => match outcome {
                Some((lifecycle, report)) => {
                    storage::append_run_and_set_evaluation(pool, request, lifecycle, report).await
                }
                None => storage::append_run(pool, request).await,
            },
            Self::Session(session) => {
                append_session(&mut session.0.lock().unwrap(), request, outcome)
            }
        }
    }

    pub async fn recalculate(
        &self,
        id: &str,
        prior_id: &str,
        confirmations: &[evaluation::Confirmation],
    ) -> Result<Evaluation, StorageError> {
        if let Self::Postgres(pool) = self {
            if is_session_id(id) {
                return Err(expired());
            }
            return storage::recalculate_evaluation(pool, id, prior_id, confirmations).await;
        }
        let Self::Session(session) = self else {
            unreachable!()
        };
        let mut data = session.0.lock().unwrap();
        let evaluation = data.evaluations.get(id).ok_or_else(expired)?;
        if evaluation.report_run_id.as_deref() != Some(prior_id) {
            return Err(error(
                "conflict",
                "The report has changed. Reload this Evaluation before confirming its items.",
            ));
        }
        let prior = evaluation
            .runs
            .iter()
            .find(|r| r.id == prior_id)
            .ok_or_else(expired)?;
        let paths = evaluation
            .snapshots
            .iter()
            .map(|s| s.source_path.clone())
            .collect::<Vec<_>>();
        let report = evaluation.accepted_report.as_ref().and_then(|r| evaluation::recalculate_report(r, confirmations, &paths))
            .ok_or(error("invalid", "Choose valid Uncertainty, Actions, or suggested qualifications before recalculating."))?;
        let request = PersistRunRequest {
            evaluation_id: id.into(), prior_run_id: Some(prior_id.into()),
            prompt: format!("Recalculate Run {prior_id} from user confirmations; retain weights and use the existing score aggregation."),
            prompt_version: prior.prompt_version.clone(), contract_version: prior.contract_version.clone(),
            model: "jobfinder.local".into(), provider: "local".into(), endpoint: "local".into(),
            effort: "user-confirmation".into(), lifecycle: "completed".into(),
            diagnostics: vec![DiagnosticInput { kind: "confirmations".into(), content: serde_json::to_vec(confirmations).unwrap() }],
        };
        append_session(&mut data, request, Some(("accepted", Some(report))))?;
        Ok(data.evaluations[id].clone())
    }
}

fn expired() -> StorageError {
    error("not_found", "This session Evaluation is no longer available. Session work is discarded on restart or when Postgres connects; start a new Evaluation.")
}

fn append_session(
    data: &mut SessionData,
    request: PersistRunRequest,
    outcome: Option<(&str, Option<serde_json::Value>)>,
) -> Result<Run, StorageError> {
    storage::validate_run_fields(&request)?;
    let evaluation = data
        .evaluations
        .get_mut(&request.evaluation_id)
        .ok_or_else(expired)?;
    if request
        .prior_run_id
        .as_ref()
        .is_some_and(|id| !evaluation.runs.iter().any(|r| &r.id == id))
    {
        return Err(error(
            "conflict",
            "The prior Run does not belong to this Evaluation.",
        ));
    }
    let now = timestamp();
    let provider = if request.provider.trim().is_empty() {
        "jev".into()
    } else {
        request.provider.clone()
    };
    let endpoint = if request.endpoint.trim().is_empty() {
        "https://api.typesafe.ai/v1/systemone".into()
    } else {
        request.endpoint.clone()
    };
    let run = Run {
        id: session_id()?,
        prior_run_id: request.prior_run_id,
        prompt: request.prompt,
        prompt_version: request.prompt_version,
        contract_version: request.contract_version,
        model: request.model,
        provider,
        endpoint,
        effort: request.effort,
        started_at: (request.lifecycle != "queued").then(|| now.clone()),
        finished_at: matches!(
            request.lifecycle.as_str(),
            "completed" | "failed" | "incomplete" | "cancelled"
        )
        .then(|| now.clone()),
        lifecycle: request.lifecycle,
        created_at: now.clone(),
        diagnostics: request
            .diagnostics
            .into_iter()
            .enumerate()
            .map(|(position, d)| RunDiagnostic {
                position: position as i32,
                kind: d.kind,
                content: d.content,
                recorded_at: now.clone(),
            })
            .collect(),
    };
    if let Some((lifecycle, report)) = outcome {
        // Retrying cannot rewrite an accepted report. Only a local recalculation selects a new report.
        if let Some(report) = report {
            data.reports.insert(run.id.clone(), report.clone());
            if evaluation.accepted_report.is_none() || run.effort == "user-confirmation" {
                evaluation.accepted_report = Some(report);
                evaluation.report_run_id = Some(run.id.clone());
            }
        }
        evaluation.lifecycle = if evaluation.accepted_report.is_some() {
            "accepted"
        } else {
            lifecycle
        }
        .into();
    }
    evaluation.runs.push(run.clone());
    Ok(run)
}
