use crate::{
    setup::{postgres_options, Config},
    sources::SourceSnapshot,
};
use serde::{Deserialize, Serialize};
use sqlx::{
    migrate::Migrator,
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool, Row,
};
use std::time::Duration;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const CONNECTION_MESSAGE: &str = "Local Evaluation storage is unavailable. Start or recover PostgreSQL, verify the saved loopback connection settings, then retry.";
const MIGRATION_MESSAGE: &str = "The Evaluation schema could not be verified or migrated. Back up the local database, verify schema ownership and free disk space, then retry; migrations only move forward.";
const OPERATION_MESSAGE: &str = "The Evaluation storage operation could not complete. Verify PostgreSQL is running and has available disk space, then retry.";
const INVALID_MESSAGE: &str = "The Evaluation request is invalid. Review required text, identifiers, lifecycle values, and size limits before retrying.";
const DOCUMENT_EXISTS_MESSAGE: &str = "Existing generated content is protected. Choose Replace to explicitly replace it, or keep the saved edits.";
const DOCUMENT_OWNER_MESSAGE: &str = "The requested Generated Document does not belong to this Evaluation. Reload local history and retry.";

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct StorageError {
    pub code: &'static str,
    pub message: &'static str,
}

fn error(code: &'static str, message: &'static str) -> StorageError {
    StorageError { code, message }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersistRunRequest {
    pub evaluation_id: String,
    pub prior_run_id: Option<String>,
    pub prompt: String,
    pub prompt_version: String,
    pub contract_version: String,
    pub model: String,
    pub effort: String,
    pub lifecycle: String,
    #[serde(default)]
    pub diagnostics: Vec<DiagnosticInput>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiagnosticInput {
    pub kind: String,
    pub content: Vec<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerateDocumentsRequest {
    pub evaluation_id: String,
    pub kinds: Vec<String>,
    pub replace_existing: bool,
    #[serde(default)]
    pub method: GenerationMethod,
    pub selection: Option<crate::algorithm::Selection>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum GenerationMethod { #[default] Algorithm, Opencode }

#[derive(Debug)]
pub struct GeneratedDocumentInput {
    pub kind: String,
    pub content: String,
}

#[derive(Debug)]
pub struct CreateEvaluationRequest {
    pub posting: String,
    pub snapshots: Vec<SnapshotInput>,
}

#[derive(Debug)]
pub struct SnapshotInput {
    pub source_path: String,
    pub content: Vec<u8>,
    pub modified_unix_ms: Option<u64>,
}

impl From<SourceSnapshot> for SnapshotInput {
    fn from(value: SourceSnapshot) -> Self {
        Self {
            source_path: value.source_path,
            content: value.content,
            modified_unix_ms: value.modified_unix_ms,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evaluation {
    pub id: String,
    pub posting: String,
    pub lifecycle: String,
    pub accepted_report: Option<serde_json::Value>,
    pub report_run_id: Option<String>,
    pub created_at: String,
    pub snapshots: Vec<Snapshot>,
    pub runs: Vec<Run>,
    pub documents: Vec<GeneratedDocument>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluationHistory {
    pub id: String,
    pub title: String,
    pub lifecycle: String,
    pub score: Option<i32>,
    pub recommendation: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub position: i32,
    pub source_path: String,
    pub content: Vec<u8>,
    pub byte_length: i64,
    pub modified_unix_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub purpose: String,
    pub prior_run_id: Option<String>,
    pub prompt: String,
    pub prompt_version: String,
    pub contract_version: String,
    pub model: String,
    pub effort: String,
    pub lifecycle: String,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub diagnostics: Vec<RunDiagnostic>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDiagnostic {
    pub position: i32,
    pub kind: String,
    pub content: Vec<u8>,
    pub recorded_at: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedDocument {
    pub id: String,
    pub kind: String,
    pub generated_content: String,
    pub content: String,
    pub updated_at: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum QualificationVerdict {
    Have,
    PartiallyHave,
    HaveNot,
}

pub struct DocumentGeneration {
    pub method: GenerationMethod,
    pub expected_cv_revision: Option<i64>,
    pub prompt: String,
    pub model: String,
    pub effort: String,
    pub duration_ms: i64,
    pub report_run_id: Option<String>,
    pub cv_workspace: Option<crate::cv::Workspace>,
    pub library_revision: Option<i64>,
    pub expected_documents: Vec<(String, String)>,
    pub prompt_build_ms: i64,
    pub model_run_ms: i64,
    pub normalization_ms: i64,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RememberedQualification {
    pub normalized_statement: String,
    pub verdict: QualificationVerdict,
    pub updated_at: String,
}

pub fn normalize_qualification(statement: &str) -> String {
    statement.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn qualification_key(statement: &str) -> Result<String, StorageError> {
    let invalid = || error("invalid", "Enter a qualification containing letters or numbers, with at most 8000 input bytes.");
    if statement.len() > 8000 {
        return Err(invalid());
    }
    let key = normalize_qualification(statement);
    if key.is_empty() {
        return Err(invalid());
    }
    Ok(key)
}

pub async fn remember_qualification(
    pool: &PgPool,
    statement: &str,
    verdict: QualificationVerdict,
) -> Result<RememberedQualification, StorageError> {
    remember_qualification_on(pool, statement, verdict).await
}

async fn remember_qualification_on<'a>(
    executor: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
    statement: &str,
    verdict: QualificationVerdict,
) -> Result<RememberedQualification, StorageError> {
    let key = qualification_key(statement)?;
    // The equality guard fails closed on a hash collision instead of overwriting another qualification.
    let row = sqlx::query("INSERT INTO remembered_qualifications (normalized_statement, verdict) VALUES ($1, $2) ON CONFLICT ((md5(normalized_statement))) DO UPDATE SET verdict = EXCLUDED.verdict, updated_at = clock_timestamp() WHERE remembered_qualifications.normalized_statement = EXCLUDED.normalized_statement RETURNING normalized_statement, verdict, updated_at::text")
        .bind(key).bind(verdict).fetch_one(executor).await.map_err(operation_error)?;
    Ok(RememberedQualification {
        normalized_statement: row.get(0), verdict: row.get(1), updated_at: row.get(2),
    })
}

pub async fn list_remembered_qualifications(pool: &PgPool) -> Result<Vec<RememberedQualification>, StorageError> {
    let rows = sqlx::query("SELECT normalized_statement, verdict, updated_at::text FROM remembered_qualifications ORDER BY normalized_statement")
        .fetch_all(pool).await.map_err(operation_error)?;
    Ok(rows.into_iter().map(|row| RememberedQualification {
        normalized_statement: row.get(0), verdict: row.get(1), updated_at: row.get(2),
    }).collect())
}

pub async fn delete_remembered_qualification(pool: &PgPool, statement: &str) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM remembered_qualifications WHERE normalized_statement = $1")
        .bind(qualification_key(statement)?).execute(pool).await.map_err(operation_error)?;
    Ok(())
}

pub fn validate_submission(posting: &str, snapshot_count: usize) -> Result<(), StorageError> {
    if posting.trim().is_empty() || posting.len() > 1024 * 1024 || snapshot_count > 64 {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    Ok(())
}

fn id(value: &str) -> Result<i64, StorageError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| error("invalid", INVALID_MESSAGE))
}

fn validate_kinds(kinds: &[String]) -> Result<Vec<String>, StorageError> {
    let mut unique = Vec::with_capacity(2);
    for kind in kinds {
        if !matches!(kind.as_str(), "cv" | "cover_letter") {
            return Err(error("invalid", INVALID_MESSAGE));
        }
        if !unique.contains(kind) {
            unique.push(kind.clone());
        }
    }
    if unique.is_empty() || unique.len() > 2 {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    Ok(unique)
}

pub fn validate_generate_documents_request(
    request: &GenerateDocumentsRequest,
) -> Result<(i64, Vec<String>), StorageError> {
    Ok((id(&request.evaluation_id)?, validate_kinds(&request.kinds)?))
}

fn validate_document_inputs(
    documents: &[GeneratedDocumentInput],
) -> Result<Vec<String>, StorageError> {
    let kinds = validate_kinds(
        &documents
            .iter()
            .map(|document| document.kind.clone())
            .collect::<Vec<_>>(),
    )?;
    if kinds.len() != documents.len()
        || documents.iter().any(|document| {
            document.content.trim().is_empty() || document.content.len() > 1024 * 1024
        })
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    Ok(kinds)
}

fn validate_document_edit(
    evaluation_id: &str,
    document_id: &str,
    content: &str,
) -> Result<(i64, i64), StorageError> {
    if content.len() > 1024 * 1024 {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    Ok((id(evaluation_id)?, id(document_id)?))
}

pub(crate) fn validate_create(request: &CreateEvaluationRequest) -> Result<(), StorageError> {
    validate_submission(&request.posting, request.snapshots.len())?;
    let mut total = 0_usize;
    for snapshot in &request.snapshots {
        total = total
            .checked_add(snapshot.content.len())
            .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
        if snapshot.source_path.is_empty()
            || snapshot.source_path.len() > 32_768
            || snapshot.content.len() > 16 * 1024 * 1024
            || snapshot
                .modified_unix_ms
                .is_some_and(|value| value > i64::MAX as u64)
        {
            return Err(error("invalid", INVALID_MESSAGE));
        }
    }
    if total > 64 * 1024 * 1024 {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    Ok(())
}

fn validate_run(request: &PersistRunRequest) -> Result<(i64, Option<i64>), StorageError> {
    let evaluation_id = id(&request.evaluation_id)?;
    let prior_run_id = request.prior_run_id.as_deref().map(id).transpose()?;
    validate_run_fields(request)?;
    Ok((evaluation_id, prior_run_id))
}

pub(crate) fn validate_run_fields(request: &PersistRunRequest) -> Result<(), StorageError> {
    let valid_text = |value: &str, limit: usize| !value.trim().is_empty() && value.len() <= limit;
    if !valid_text(&request.prompt, 1024 * 1024)
        || !valid_text(&request.prompt_version, 128)
        || !valid_text(&request.contract_version, 128)
        || !valid_text(&request.model, 256)
        || !valid_text(&request.effort, 128)
        || !matches!(
            request.lifecycle.as_str(),
            "queued" | "running" | "completed" | "failed" | "incomplete" | "cancelled"
        )
        || request.diagnostics.len() > 1024
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    let mut total = 0_usize;
    for diagnostic in &request.diagnostics {
        total = total
            .checked_add(diagnostic.content.len())
            .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
        if diagnostic.kind.is_empty()
            || diagnostic.kind.len() > 32
            || !diagnostic
                .kind
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            || diagnostic.content.len() > 16 * 1024 * 1024
        {
            return Err(error("invalid", INVALID_MESSAGE));
        }
    }
    if total > 64 * 1024 * 1024 {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    Ok(())
}

pub async fn connect(config: &Config) -> Result<PgPool, StorageError> {
    let options = postgres_options(config).map_err(|diagnostic| {
        error(
            diagnostic.status,
            match diagnostic.status {
                "missing" => "Evaluation storage credentials are missing. Complete the one-time PostgreSQL setup to save credentials in the OS credential manager, then retry.",
                "invalid" => "Evaluation storage settings are invalid. Save a loopback PostgreSQL host, valid port, and database/user names, then retry.",
                _ => CONNECTION_MESSAGE,
            },
        )
    })?;
    connect_with_options(options).await
}

async fn connect_with_options(options: PgConnectOptions) -> Result<PgPool, StorageError> {
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(4))
        .connect_with(options)
        .await
        .map_err(connect_error)?;
    match tokio::time::timeout(Duration::from_secs(8), MIGRATOR.run(&pool)).await {
        Ok(Ok(())) => Ok(pool),
        Ok(Err(_)) => {
            pool.close().await;
            Err(error("migration", MIGRATION_MESSAGE))
        }
        Err(_) => {
            pool.close().await;
            Err(error("unavailable", MIGRATION_MESSAGE))
        }
    }
}

fn availability_code(code: Option<&str>) -> &'static str {
    if code.is_some_and(|code| {
        code.starts_with("08")
            || code.starts_with("53")
            || matches!(code, "57P01" | "57P02" | "57P03")
    }) {
        "unavailable"
    } else {
        "invalid"
    }
}

fn connect_error(error_value: sqlx::Error) -> StorageError {
    match error_value {
        sqlx::Error::Database(database) => error(
            availability_code(database.code().as_deref()),
            CONNECTION_MESSAGE,
        ),
        _ => error("unavailable", CONNECTION_MESSAGE),
    }
}

fn operation_error(_: sqlx::Error) -> StorageError {
    error("unavailable", OPERATION_MESSAGE)
}

pub async fn create_evaluation(
    pool: &PgPool,
    request: CreateEvaluationRequest,
) -> Result<Evaluation, StorageError> {
    validate_create(&request)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    let row = sqlx::query(
        "INSERT INTO evaluations (posting) VALUES ($1) RETURNING id::text, created_at::text",
    )
    .bind(&request.posting)
    .fetch_one(&mut *transaction)
    .await
    .map_err(operation_error)?;
    let evaluation_id: String = row.get(0);
    let created_at: String = row.get(1);
    let evaluation_number = id(&evaluation_id)?;
    let mut snapshots = Vec::with_capacity(request.snapshots.len());
    for (position, snapshot) in request.snapshots.into_iter().enumerate() {
        let position = i32::try_from(position).map_err(|_| error("invalid", INVALID_MESSAGE))?;
        let byte_length =
            i64::try_from(snapshot.content.len()).map_err(|_| error("invalid", INVALID_MESSAGE))?;
        let modified_unix_ms = snapshot.modified_unix_ms.map(|value| value as i64);
        sqlx::query("INSERT INTO source_snapshots (evaluation_id, position, source_path, content, byte_length, modified_unix_ms) VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(evaluation_number)
            .bind(position)
            .bind(&snapshot.source_path)
            .bind(&snapshot.content)
            .bind(byte_length)
            .bind(modified_unix_ms)
            .execute(&mut *transaction)
            .await
            .map_err(operation_error)?;
        snapshots.push(Snapshot {
            position,
            source_path: snapshot.source_path,
            content: snapshot.content,
            byte_length,
            modified_unix_ms,
        });
    }
    sqlx::query("UPDATE evaluations SET inputs_sealed = TRUE WHERE id = $1")
        .bind(evaluation_number)
        .execute(&mut *transaction)
        .await
        .map_err(operation_error)?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(Evaluation {
        id: evaluation_id,
        posting: request.posting,
        lifecycle: "submitted".into(),
        accepted_report: None,
        report_run_id: None,
        created_at,
        snapshots,
        runs: Vec::new(),
        documents: Vec::new(),
    })
}

async fn check_evaluation_link(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    evaluation_id: i64,
    prior_run_id: Option<i64>,
    lock: &str,
) -> Result<(), StorageError> {
    let query = format!("SELECT id FROM evaluations WHERE id = $1 {lock}");
    if sqlx::query(&query)
        .bind(evaluation_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(operation_error)?
        .is_none()
    {
        return Err(error(
            "not_found",
            "The requested Evaluation was not found. Reload local history and retry with an existing Evaluation.",
        ));
    }
    if let Some(prior_run_id) = prior_run_id {
        let linked = sqlx::query("SELECT id FROM runs WHERE evaluation_id = $1 AND id = $2")
            .bind(evaluation_id)
            .bind(prior_run_id)
            .fetch_optional(&mut **transaction)
            .await
            .map_err(operation_error)?
            .is_some();
        if !linked {
            return Err(error("conflict", "The prior Run does not belong to this Evaluation. Reload the Evaluation and retry with one of its Runs."));
        }
    }
    Ok(())
}

async fn insert_run(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    evaluation_id: i64,
    prior_run_id: Option<i64>,
    request: PersistRunRequest,
    duration_ms: Option<i64>,
) -> Result<Run, StorageError> {
    let terminal = matches!(
        request.lifecycle.as_str(),
        "completed" | "failed" | "incomplete" | "cancelled"
    );
    let started = request.lifecycle != "queued";
    let row = sqlx::query("INSERT INTO runs (evaluation_id, prior_run_id, prompt, prompt_version, contract_version, model, effort, lifecycle, started_at, finished_at, duration_ms) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, CASE WHEN $9 THEN clock_timestamp() END, CASE WHEN $10 THEN clock_timestamp() END, $11) RETURNING id::text, created_at::text, started_at::text, finished_at::text")
        .bind(evaluation_id)
        .bind(prior_run_id)
        .bind(&request.prompt)
        .bind(&request.prompt_version)
        .bind(&request.contract_version)
        .bind(&request.model)
        .bind(&request.effort)
        .bind(&request.lifecycle)
        .bind(started)
        .bind(terminal)
        .bind(duration_ms)
        .fetch_one(&mut **transaction)
        .await
        .map_err(operation_error)?;
    let run_number: String = row.get(0);
    let created_at: String = row.get(1);
    let started_at: Option<String> = row.get(2);
    let finished_at: Option<String> = row.get(3);
    let run_id = id(&run_number)?;
    let mut diagnostics = Vec::with_capacity(request.diagnostics.len());
    for (position, diagnostic) in request.diagnostics.into_iter().enumerate() {
        let position = i32::try_from(position).map_err(|_| error("invalid", INVALID_MESSAGE))?;
        let row = sqlx::query("INSERT INTO diagnostics (evaluation_id, run_id, position, kind, content) VALUES ($1, $2, $3, $4, $5) RETURNING recorded_at::text")
            .bind(evaluation_id)
            .bind(run_id)
            .bind(position)
            .bind(&diagnostic.kind)
            .bind(&diagnostic.content)
            .fetch_one(&mut **transaction)
            .await
            .map_err(operation_error)?;
        diagnostics.push(RunDiagnostic {
            position,
            kind: diagnostic.kind,
            content: diagnostic.content,
            recorded_at: row.get(0),
        });
    }
    Ok(Run {
        id: run_number,
        purpose: "evaluation".into(),
        prior_run_id: request.prior_run_id,
        prompt: request.prompt,
        prompt_version: request.prompt_version,
        contract_version: request.contract_version,
        model: request.model,
        effort: request.effort,
        lifecycle: request.lifecycle,
        created_at,
        started_at,
        finished_at,
        diagnostics,
    })
}

pub async fn append_run(pool: &PgPool, request: PersistRunRequest) -> Result<Run, StorageError> {
    let (evaluation_id, prior_run_id) = validate_run(&request)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    check_evaluation_link(
        &mut transaction,
        evaluation_id,
        prior_run_id,
        "FOR KEY SHARE",
    )
    .await?;
    let run = insert_run(&mut transaction, evaluation_id, prior_run_id, request, None).await?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(run)
}

/// Atomic terminal write: one Run plus its diagnostics and the owning
/// Evaluation lifecycle/accepted report commit together, so a valid report is
/// never stored without its completed Run and vice versa.
pub async fn append_run_and_set_evaluation(
    pool: &PgPool,
    request: PersistRunRequest,
    evaluation_lifecycle: &str,
    report: Option<serde_json::Value>,
) -> Result<Run, StorageError> {
    if !matches!(
        evaluation_lifecycle,
        "submitted" | "running" | "accepted" | "failed" | "incomplete" | "cancelled"
    ) || (evaluation_lifecycle == "accepted") != report.is_some()
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    let (evaluation_id, prior_run_id) = validate_run(&request)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    check_evaluation_link(&mut transaction, evaluation_id, prior_run_id, "FOR UPDATE").await?;
    let run = insert_run(&mut transaction, evaluation_id, prior_run_id, request, None).await?;
    // A recovery Run must not erase the Evaluation's prior accepted report.
    // Its own terminal state and diagnostics remain visible in the appended Run.
    sqlx::query("UPDATE evaluations SET lifecycle = CASE WHEN accepted_report IS NOT NULL AND $1 != 'accepted' THEN 'accepted' ELSE $1 END, accepted_report = COALESCE($2, accepted_report) WHERE id = $3")
        .bind(evaluation_lifecycle)
        .bind(report.map(sqlx::types::Json))
        .bind(evaluation_id)
        .execute(&mut *transaction)
        .await
        .map_err(operation_error)?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(run)
}

pub async fn recalculate_evaluation(
    pool: &PgPool,
    evaluation_id: &str,
    prior_run_id: &str,
    confirmations: &[crate::evaluation::Confirmation],
) -> Result<Evaluation, StorageError> {
    let started = std::time::Instant::now();
    let evaluation_number = id(evaluation_id)?;
    let prior_number = id(prior_run_id)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    check_evaluation_link(&mut transaction, evaluation_number, Some(prior_number), "FOR UPDATE").await?;
    let evaluation = load_evaluation_on(&mut transaction, evaluation_id).await?;
    if evaluation.report_run_id.as_deref() != Some(prior_run_id) {
        return Err(error("conflict", "The report has changed. Reload this Evaluation before confirming its items."));
    }
    let prior = evaluation.runs.iter().find(|run| run.id == prior_run_id)
        .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
    let original = evaluation.accepted_report.as_ref().ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
    let paths = evaluation.snapshots.iter().map(|s| s.source_path.clone()).collect::<Vec<_>>();
    let normalization_started = std::time::Instant::now();
    let report = crate::evaluation::recalculate_report(original, confirmations, &paths)
        .ok_or_else(|| error("invalid", "Choose valid Uncertainty, Actions, or suggested qualifications before recalculating."))?;
    let normalization_ms = normalization_started.elapsed().as_millis() as i64;
    let prompt_started = std::time::Instant::now();
    let request = PersistRunRequest {
        evaluation_id: evaluation_id.into(), prior_run_id: Some(prior_run_id.into()),
        prompt: format!("Recalculate Run {prior_run_id} from user confirmations; retain weights and use the existing score aggregation."),
        prompt_version: prior.prompt_version.clone(), contract_version: prior.contract_version.clone(),
        model: "jobfinder.local".into(), effort: "user-confirmation".into(), lifecycle: "completed".into(),
        diagnostics: vec![DiagnosticInput {
            kind: "confirmations".into(),
            content: serde_json::to_vec(confirmations).map_err(|_| error("invalid", INVALID_MESSAGE))?,
        }],
    };
    let prompt_build_ms = prompt_started.elapsed().as_millis() as i64;
    validate_run(&request)?;
    let persistence_started = std::time::Instant::now();
    for confirmation in confirmations {
        let statement = original["criteria"][confirmation.criterion_index]["title"].as_str()
            .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
        remember_qualification_on(&mut *transaction, statement, confirmation.verdict).await?;
    }
    let run = insert_run(&mut transaction, evaluation_number, Some(prior_number), request, Some(started.elapsed().as_millis() as i64)).await?;
    sqlx::query("INSERT INTO recalculated_reports (evaluation_id, run_id, report) VALUES ($1, $2, $3)")
        .bind(evaluation_number).bind(id(&run.id)?).bind(sqlx::types::Json(report))
        .execute(&mut *transaction).await.map_err(operation_error)?;
    sqlx::query("INSERT INTO run_stage_timings (run_id, prompt_build_ms, model_run_ms, normalization_ms, persistence_ms) VALUES ($1, $2, 0, $3, $4)")
        .bind(id(&run.id)?).bind(prompt_build_ms).bind(normalization_ms).bind(persistence_started.elapsed().as_millis() as i64)
        .execute(&mut *transaction).await.map_err(operation_error)?;
    transaction.commit().await.map_err(operation_error)?;
    load_evaluation(pool, evaluation_id).await
}

pub async fn generated_documents_exist(
    pool: &PgPool,
    evaluation_id: &str,
    kinds: &[String],
) -> Result<bool, StorageError> {
    let evaluation_id = id(evaluation_id)?;
    let kinds = validate_kinds(kinds)?;
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM generated_documents WHERE evaluation_id = $1 AND kind = ANY($2))",
    )
    .bind(evaluation_id)
    .bind(kinds)
    .fetch_one(pool)
    .await
    .map_err(operation_error)
}

pub async fn persist_generated_documents(
    pool: &PgPool,
    evaluation_id: &str,
    documents: Vec<GeneratedDocumentInput>,
    replace_existing: bool,
    generation: DocumentGeneration,
) -> Result<Vec<GeneratedDocument>, StorageError> {
    let persistence_started = std::time::Instant::now();
    let evaluation_id = id(evaluation_id)?;
    let kinds = validate_document_inputs(&documents)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    let accepted = sqlx::query(
        "SELECT id FROM evaluations WHERE id = $1 AND lifecycle = 'accepted' AND accepted_report IS NOT NULL FOR UPDATE",
    )
    .bind(evaluation_id)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(operation_error)?
    .is_some();
    if !accepted {
        return Err(error(
            "conflict",
            "Generated Documents require an accepted Evaluation with its accepted report. Reload local history and choose an accepted Evaluation.",
        ));
    }
    if !replace_existing
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM generated_documents WHERE evaluation_id = $1 AND kind = ANY($2))",
        )
        .bind(evaluation_id)
        .bind(&kinds)
        .fetch_one(&mut *transaction)
        .await
        .map_err(operation_error)?
    {
        return Err(error("conflict", DOCUMENT_EXISTS_MESSAGE));
    }
    let report_run_id: Option<String> = sqlx::query_scalar("SELECT run_id::text FROM current_evaluation_reports WHERE evaluation_id = $1")
        .bind(evaluation_id).fetch_one(&mut *transaction).await.map_err(operation_error)?;
    if report_run_id != generation.report_run_id {
        return Err(error("stale_cv", "The accepted report changed during generation. Retry with the current report."));
    }
    let rows = sqlx::query("SELECT kind, updated_at::text FROM generated_documents WHERE evaluation_id = $1 AND kind = ANY($2) FOR UPDATE")
        .bind(evaluation_id).bind(&kinds).fetch_all(&mut *transaction).await.map_err(operation_error)?;
    let versions: std::collections::BTreeMap<String, String> = rows.into_iter().map(|row| (row.get(0), row.get(1))).collect();
    if versions != generation.expected_documents.into_iter().collect() {
        return Err(error("stale_cv", "Document edits changed during generation. Reload before explicitly replacing the current document."));
    }
    if let Some(workspace) = &generation.cv_workspace {
        let mut workspace = workspace.clone();
        workspace.dismissed.clear();
        crate::cv::save_on(&mut transaction, evaluation_id, &workspace, false).await?;
    }
    if let Some(expected) = generation.expected_cv_revision {
        let revision = sqlx::query_scalar::<_, i64>("SELECT revision FROM cv_workspaces WHERE evaluation_id = $1")
            .bind(evaluation_id).fetch_optional(&mut *transaction).await.map_err(operation_error)?.unwrap_or(0);
        if revision != expected { return Err(error("stale_cv", "Known CV facts or conflicts changed during generation. Reload Content Selection and retry.")); }
    }
    if let Some(expected) = generation.library_revision {
        let revision: i64 = sqlx::query_scalar("SELECT revision FROM application_content_library WHERE id = TRUE FOR SHARE")
            .fetch_one(&mut *transaction).await.map_err(operation_error)?;
        if revision != expected { return Err(crate::algorithm::stale()); }
    }
    let run_id: i64 = sqlx::query_scalar("INSERT INTO runs (evaluation_id, purpose, prompt, prompt_version, contract_version, model, effort, lifecycle, started_at, finished_at, duration_ms) VALUES ($1, 'document_generation', $2, $3, $4, $5, $6, 'completed', clock_timestamp(), clock_timestamp(), $7) RETURNING id")
        .bind(evaluation_id).bind(&generation.prompt).bind(if generation.method == GenerationMethod::Algorithm { "documents.algorithm.v1" } else { crate::opencode::DOCUMENTS_PROMPT_VERSION }).bind(crate::opencode::CONTRACT_VERSION)
        .bind(&generation.model).bind(&generation.effort).bind(generation.duration_ms)
        .fetch_one(&mut *transaction).await.map_err(operation_error)?;
    let mut persisted = Vec::with_capacity(documents.len());
    for document in documents {
        let row = sqlx::query("INSERT INTO generated_documents (evaluation_id, kind, generated_content, content, generation_run_id) VALUES ($1, $2, $3, $3, $4) ON CONFLICT (evaluation_id, kind) DO UPDATE SET generated_content = EXCLUDED.generated_content, content = EXCLUDED.content, generation_run_id = EXCLUDED.generation_run_id, updated_at = clock_timestamp() RETURNING id::text, kind, generated_content, content, updated_at::text")
            .bind(evaluation_id)
            .bind(&document.kind)
            .bind(&document.content)
            .bind(run_id)
            .fetch_one(&mut *transaction)
            .await
            .map_err(operation_error)?;
        persisted.push(GeneratedDocument {
            id: row.get(0),
            kind: row.get(1),
            generated_content: row.get(2),
            content: row.get(3),
            updated_at: row.get(4),
        });
    }
    sqlx::query("INSERT INTO run_stage_timings (run_id, prompt_build_ms, model_run_ms, normalization_ms, persistence_ms) VALUES ($1, $2, $3, $4, $5)")
        .bind(run_id).bind(generation.prompt_build_ms).bind(generation.model_run_ms).bind(generation.normalization_ms)
        .bind(persistence_started.elapsed().as_millis() as i64).execute(&mut *transaction).await.map_err(operation_error)?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(persisted)
}

pub async fn save_generated_document(
    pool: &PgPool,
    evaluation_id: &str,
    document_id: &str,
    content: String,
) -> Result<GeneratedDocument, StorageError> {
    let (evaluation_id, document_id) =
        validate_document_edit(evaluation_id, document_id, &content)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    let row = sqlx::query("UPDATE generated_documents SET content = $1, updated_at = clock_timestamp() WHERE id = $2 AND evaluation_id = $3 RETURNING id::text, kind, generated_content, content, updated_at::text")
        .bind(content)
        .bind(document_id)
        .bind(evaluation_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(operation_error)?
        .ok_or_else(|| error("not_found", DOCUMENT_OWNER_MESSAGE))?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(GeneratedDocument {
        id: row.get(0),
        kind: row.get(1),
        generated_content: row.get(2),
        content: row.get(3),
        updated_at: row.get(4),
    })
}

pub async fn load_evaluation(
    pool: &PgPool,
    evaluation_id: &str,
) -> Result<Evaluation, StorageError> {
    let mut connection = pool.acquire().await.map_err(operation_error)?;
    load_evaluation_on(&mut connection, evaluation_id).await
}

async fn load_evaluation_on(
    connection: &mut sqlx::PgConnection,
    evaluation_id: &str,
) -> Result<Evaluation, StorageError> {
    let evaluation_id = id(evaluation_id)?;
    let row = sqlx::query("SELECT e.id::text, posting, lifecycle, c.report, created_at::text, c.run_id::text FROM evaluations e JOIN current_evaluation_reports c ON c.evaluation_id = e.id WHERE e.id = $1")
        .bind(evaluation_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(operation_error)?
        .ok_or_else(|| error("not_found", "The requested Evaluation was not found. Reload local history and choose an existing Evaluation."))?;
    let snapshot_rows = sqlx::query("SELECT position, source_path, content, byte_length, modified_unix_ms FROM source_snapshots WHERE evaluation_id = $1 ORDER BY position")
        .bind(evaluation_id)
        .fetch_all(&mut *connection)
        .await
        .map_err(operation_error)?;
    let run_rows = sqlx::query("SELECT id, id::text, prior_run_id::text, prompt, prompt_version, contract_version, model, effort, lifecycle, created_at::text, started_at::text, finished_at::text, purpose FROM runs WHERE evaluation_id = $1 ORDER BY runs.created_at, runs.id")
        .bind(evaluation_id)
        .fetch_all(&mut *connection)
        .await
        .map_err(operation_error)?;
    let mut runs = Vec::with_capacity(run_rows.len());
    for run_row in run_rows {
        let run_id: i64 = run_row.get(0);
        let diagnostic_rows = sqlx::query("SELECT position, kind, content, recorded_at::text FROM diagnostics WHERE run_id = $1 ORDER BY position")
            .bind(run_id)
            .fetch_all(&mut *connection)
            .await
            .map_err(operation_error)?;
        runs.push(Run {
            id: run_row.get(1),
            purpose: run_row.get(12),
            prior_run_id: run_row.get(2),
            prompt: run_row.get(3),
            prompt_version: run_row.get(4),
            contract_version: run_row.get(5),
            model: run_row.get(6),
            effort: run_row.get(7),
            lifecycle: run_row.get(8),
            created_at: run_row.get(9),
            started_at: run_row.get(10),
            finished_at: run_row.get(11),
            diagnostics: diagnostic_rows
                .into_iter()
                .map(|diagnostic| RunDiagnostic {
                    position: diagnostic.get(0),
                    kind: diagnostic.get(1),
                    content: diagnostic.get(2),
                    recorded_at: diagnostic.get(3),
                })
                .collect(),
        });
    }
    let document_rows = sqlx::query("SELECT id::text, kind, generated_content, content, updated_at::text FROM generated_documents WHERE evaluation_id = $1 ORDER BY kind")
        .bind(evaluation_id)
        .fetch_all(&mut *connection)
        .await
        .map_err(operation_error)?;
    Ok(Evaluation {
        id: row.get(0),
        posting: row.get(1),
        lifecycle: row.get(2),
        accepted_report: row.get(3),
        report_run_id: row.get(5),
        created_at: row.get(4),
        snapshots: snapshot_rows
            .into_iter()
            .map(|snapshot| Snapshot {
                position: snapshot.get(0),
                source_path: snapshot.get(1),
                content: snapshot.get(2),
                byte_length: snapshot.get(3),
                modified_unix_ms: snapshot.get(4),
            })
            .collect(),
        runs,
        documents: document_rows
            .into_iter()
            .map(|document| GeneratedDocument {
                id: document.get(0),
                kind: document.get(1),
                generated_content: document.get(2),
                content: document.get(3),
                updated_at: document.get(4),
            })
            .collect(),
    })
}

pub async fn list_evaluations(pool: &PgPool) -> Result<Vec<EvaluationHistory>, StorageError> {
    let rows = sqlx::query("SELECT e.id::text, LEFT(SPLIT_PART(posting, E'\\n', 1), 240), lifecycle, (c.report ->> 'score')::integer, c.report ->> 'recommendation', created_at::text FROM evaluations e JOIN current_evaluation_reports c ON c.evaluation_id = e.id ORDER BY created_at DESC, e.id DESC LIMIT 100")
        .fetch_all(pool)
        .await
        .map_err(operation_error)?;
    Ok(rows
        .into_iter()
        .map(|row| EvaluationHistory {
            id: row.get(0),
            title: row.get(1),
            lifecycle: row.get(2),
            score: row.get(3),
            recommendation: row.get(4),
            created_at: row.get(5),
        })
        .collect())
}

pub async fn delete_evaluation(pool: &PgPool, evaluation_id: &str) -> Result<(), StorageError> {
    let result = sqlx::query("DELETE FROM evaluations WHERE id = $1")
        .bind(id(evaluation_id)?)
        .execute(pool)
        .await
        .map_err(operation_error)?;
    if result.rows_affected() == 0 {
        return Err(error(
            "not_found",
            "The requested Evaluation was not found. Reload local history before retrying deletion.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Executor;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn snapshot(path: &str, content: &[u8]) -> SnapshotInput {
        SnapshotInput {
            source_path: path.into(),
            content: content.into(),
            modified_unix_ms: Some(1),
        }
    }

    fn run(evaluation_id: &str, prior_run_id: Option<String>) -> PersistRunRequest {
        PersistRunRequest {
            evaluation_id: evaluation_id.into(),
            prior_run_id,
            prompt: "frozen prompt".into(),
            prompt_version: "prompt.v1".into(),
            contract_version: "jobfinder.run.v1".into(),
            model: "test-model".into(),
            effort: "medium".into(),
            lifecycle: "completed".into(),
            diagnostics: vec![DiagnosticInput {
                kind: "raw".into(),
                content: vec![0, 255, b'\n'],
            }],
        }
    }

    #[test]
    fn validation_and_recovery_classification_are_fixed_and_redacted() {
        assert_eq!(validate_submission("", 0).unwrap_err().code, "invalid");
        assert_eq!(
            validate_submission("posting", 65).unwrap_err().code,
            "invalid"
        );
        assert_eq!(
            id("postgres://user:SECRET@host/db").unwrap_err().code,
            "invalid"
        );
        let mut invalid_run = run("1", None);
        invalid_run.lifecycle = "SECRET-state".into();
        assert_eq!(validate_run(&invalid_run).unwrap_err().code, "invalid");
        invalid_run.lifecycle = "failed".into();
        invalid_run.diagnostics[0].kind = "bad kind".into();
        assert_eq!(validate_run(&invalid_run).unwrap_err().code, "invalid");
        for code in ["08006", "53300", "57P01", "57P02", "57P03"] {
            assert_eq!(availability_code(Some(code)), "unavailable");
        }
        assert_eq!(availability_code(Some("28P01")), "invalid");
        for message in [
            CONNECTION_MESSAGE,
            MIGRATION_MESSAGE,
            OPERATION_MESSAGE,
            INVALID_MESSAGE,
        ] {
            assert!(!message.contains("SECRET"));
            assert!(message.contains("retry") || message.contains("Review"));
        }
    }

    #[test]
    fn generated_document_requests_and_edits_are_bounded_and_redacted() {
        let request = GenerateDocumentsRequest {
            evaluation_id: "1".into(),
            kinds: vec!["cv".into(), "cv".into(), "cover_letter".into()],
            replace_existing: false,
            method: GenerationMethod::Algorithm, selection: None,
        };
        assert_eq!(
            validate_generate_documents_request(&request).unwrap().1,
            vec!["cv", "cover_letter"]
        );
        let invalid = GenerateDocumentsRequest {
            kinds: vec!["letter-SECRET".into()],
            ..request
        };
        assert_eq!(
            validate_generate_documents_request(&invalid)
                .unwrap_err()
                .code,
            "invalid"
        );
        assert!(validate_document_edit("1", "2", "").is_ok());
        assert_eq!(
            validate_document_edit("1", "2", &"x".repeat(1024 * 1024 + 1))
                .unwrap_err()
                .code,
            "invalid"
        );
    }

    #[tokio::test]
    async fn postgres_remembered_qualifications_latest_wins_and_delete() {
        let Ok(url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; remembered qualification integration coverage was not run.");
            return;
        };
        let options: PgConnectOptions = url.parse().unwrap();
        let admin = PgPoolOptions::new().max_connections(1).connect_with(options.clone()).await.unwrap();
        let database = format!("jobfinder_qualifications_{}_{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos());
        admin.execute(format!("CREATE DATABASE \"{database}\"").as_str()).await.unwrap();
        let pool = connect_with_options(options.database(&database)).await.unwrap();
        let exercise_pool = pool.clone();
        let outcome = tokio::spawn(async move {
            assert!(list_remembered_qualifications(&exercise_pool).await.unwrap().is_empty());
            let remembered = remember_qualification(&exercise_pool, "  German—B2! ", QualificationVerdict::Have).await.unwrap();
            assert_eq!(remembered.normalized_statement, "german b2");
            assert_eq!(remembered.verdict, QualificationVerdict::Have);
            tokio::time::sleep(Duration::from_millis(2)).await;
            let updated = remember_qualification(&exercise_pool, "GERMAN,  B2", QualificationVerdict::HaveNot).await.unwrap();
            assert_ne!(updated.updated_at, remembered.updated_at);
            assert_eq!(updated.verdict, QualificationVerdict::HaveNot);
            assert_eq!(list_remembered_qualifications(&exercise_pool).await.unwrap(), vec![updated]);
            let partial = remember_qualification(&exercise_pool, "German B2", QualificationVerdict::PartiallyHave).await.unwrap();
            assert_eq!(partial.verdict, QualificationVerdict::PartiallyHave);
            assert_eq!(list_remembered_qualifications(&exercise_pool).await.unwrap(), vec![partial]);
            assert!(sqlx::query("INSERT INTO remembered_qualifications (normalized_statement, verdict) VALUES ('invalid verdict', 'maybe')")
                .execute(&exercise_pool).await.is_err());
            assert!(sqlx::query("INSERT INTO remembered_qualifications (normalized_statement, verdict) VALUES ('german b2', 'have')")
                .execute(&exercise_pool).await.is_err());
            for invalid in ["...".to_string(), "x".repeat(8001), " ".repeat(8001)] {
                assert_eq!(remember_qualification(&exercise_pool, &invalid, QualificationVerdict::Have).await.unwrap_err().code, "invalid");
            }
            // Multibyte statements can exceed the old 2000-byte B-tree key limit.
            let long = "\u{e9}".repeat(1500);
            let long_remembered = remember_qualification(&exercise_pool, &long, QualificationVerdict::Have).await.unwrap();
            assert_eq!(long_remembered.normalized_statement.len(), 3000);
            delete_remembered_qualification(&exercise_pool, &long).await.unwrap();
            let retained = remember_qualification(&exercise_pool, "SQL systems", QualificationVerdict::Have).await.unwrap();
            delete_remembered_qualification(&exercise_pool, "German B2.").await.unwrap();
            delete_remembered_qualification(&exercise_pool, "German B2").await.unwrap();
            assert_eq!(list_remembered_qualifications(&exercise_pool).await.unwrap(), vec![retained]);
            delete_remembered_qualification(&exercise_pool, "SQL systems").await.unwrap();
            assert!(list_remembered_qualifications(&exercise_pool).await.unwrap().is_empty());
        }).await;
        pool.close().await;
        admin.execute(format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str()).await.unwrap();
        admin.close().await;
        outcome.expect("Remembered qualification integration assertions failed");
    }

    #[tokio::test]
    async fn postgres_recalculation_is_atomic_linked_and_immutable() {
        use crate::evaluation::Confirmation;
        use serde_json::json;
        let Ok(url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; recalculation integration coverage was not run.");
            return;
        };
        let options: PgConnectOptions = url.parse().unwrap();
        let admin = PgPoolOptions::new().max_connections(1).connect_with(options.clone()).await.unwrap();
        let database = format!("jobfinder_recalculate_{}_{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos());
        admin.execute(format!("CREATE DATABASE \"{database}\"").as_str()).await.unwrap();
        let pool = connect_with_options(options.database(&database)).await.unwrap();
        let exercise_pool = pool.clone();
        let outcome = tokio::spawn(async move {
            let pool = &exercise_pool;
            let evaluation = create_evaluation(pool, CreateEvaluationRequest {
                posting: "German B2\nRust systems".into(), snapshots: vec![snapshot("cv.md", b"career")],
            }).await.unwrap();
            let report = json!({"score": 0, "recommendation": "Insufficient evidence", "criteria": [
                {"title": "German B2", "weight": 80, "status": "unknown", "rationale": "No evidence.", "evidence": []},
                {"title": "Rust systems", "weight": 20, "status": "unknown", "rationale": "No evidence.", "evidence": []}
            ], "strengths": [], "gaps": [], "uncertainty": ["German B2", "Rust systems"], "conflicts": [],
               "actions": ["Verify evidence for: German B2", "Verify evidence for: Rust systems"], "sources": []});
            let mut request = run(&evaluation.id, None);
            request.prompt_version = "evaluation.jev.v2".into();
            let original = append_run_and_set_evaluation(pool, request, "accepted", Some(report.clone())).await.unwrap();
            let before = serde_json::to_value(load_evaluation(pool, &evaluation.id).await.unwrap()).unwrap();
            let choices = [Confirmation { criterion_index: 0, verdict: QualificationVerdict::Have },
                Confirmation { criterion_index: 1, verdict: QualificationVerdict::HaveNot }];
            // Fail the second memory write: neither the first verdict nor the Run/report may survive.
            pool.execute("ALTER TABLE remembered_qualifications ADD CONSTRAINT test_failure CHECK (normalized_statement <> 'rust systems')").await.unwrap();
            assert!(recalculate_evaluation(pool, &evaluation.id, &original.id, &choices).await.is_err());
            assert_eq!(serde_json::to_value(load_evaluation(pool, &evaluation.id).await.unwrap()).unwrap(), before);
            assert!(list_remembered_qualifications(pool).await.unwrap().is_empty());
            pool.execute("ALTER TABLE remembered_qualifications DROP CONSTRAINT test_failure").await.unwrap();
            let first = recalculate_evaluation(pool, &evaluation.id, &original.id, &choices[..1]).await.unwrap();
            assert_eq!(first.accepted_report.as_ref().unwrap()["score"], 80);
            let second = recalculate_evaluation(pool, &evaluation.id, first.report_run_id.as_deref().unwrap(), &choices[1..]).await.unwrap();
            let recalculated = second.runs.last().unwrap();
            assert_eq!(recalculated.prior_run_id, first.report_run_id);
            assert_eq!(recalculated.prompt_version, original.prompt_version);
            assert_eq!(recalculated.contract_version, original.contract_version);
            assert_eq!(second.runs.len(), 3);
            assert_eq!(second.accepted_report.as_ref().unwrap()["recommendation"], "Strong match");
            assert_eq!(second.accepted_report.as_ref().unwrap()["criteria"][1]["status"], "misses");
            assert_eq!(serde_json::to_value(&second.snapshots).unwrap(), before["snapshots"]);
            assert_eq!(serde_json::to_value(&second.runs[0]).unwrap(), before["runs"][0]);
            let sealed: serde_json::Value = sqlx::query_scalar("SELECT accepted_report FROM evaluations WHERE id = $1")
                .bind(id(&evaluation.id).unwrap()).fetch_one(pool).await.unwrap();
            assert_eq!(sealed, report);
            assert_eq!(list_evaluations(pool).await.unwrap()[0].score, Some(80));
            let memories = list_remembered_qualifications(pool).await.unwrap();
            assert_eq!(memories.len(), 2);
            assert_eq!(memories[0].verdict, QualificationVerdict::Have);
            assert_eq!(memories[1].verdict, QualificationVerdict::HaveNot);
            assert_eq!(recalculate_evaluation(pool, &evaluation.id, &original.id, &choices).await.unwrap_err().code, "conflict");
            for query in ["UPDATE recalculated_reports SET report = '{}'", "UPDATE evaluations SET accepted_report = '{}'",
                "UPDATE source_snapshots SET content = content", "UPDATE diagnostics SET content = content"] {
                assert!(pool.execute(query).await.is_err(), "{query}");
            }
            assert_eq!(load_evaluation(pool, &evaluation.id).await.unwrap().report_run_id, second.report_run_id);
            delete_evaluation(pool, &evaluation.id).await.unwrap();
            assert!(list_evaluations(pool).await.unwrap().is_empty());
            // Confirming a rephrasing persists its own exact key for the next Evaluation.
            let posting = "German B2 certification\nRust systems experience";
            let requirements = crate::evaluation::requirements(posting);
            let classes = requirements.iter().map(|r| (r.id.clone(), crate::jev::Answer {
                kind: "choice".into(), choice: "must_have".into(), confidence: 1.0,
                probabilities: std::collections::BTreeMap::from([("must_have".into(), 1.0)]),
            })).collect();
            let remembered = memories.into_iter().map(|q| (q.normalized_statement, q.verdict)).collect();
            let suggested = crate::evaluation::build_report_with_qualifications(&requirements, &[], &classes,
                &Default::default(), false, &remembered, &Default::default()).unwrap();
            assert_eq!(suggested["criteria"][0]["suggestion"]["verdict"], "have");
            assert_eq!(suggested["criteria"][1]["suggestion"]["verdict"], "have_not");
            let rephrased = create_evaluation(pool, CreateEvaluationRequest { posting: posting.into(), snapshots: vec![] }).await.unwrap();
            let prior = append_run_and_set_evaluation(pool, run(&rephrased.id, None), "accepted", Some(suggested.clone())).await.unwrap();
            let confirmed = recalculate_evaluation(pool, &rephrased.id, &prior.id, &choices).await.unwrap();
            assert_eq!(confirmed.accepted_report.unwrap()["score"], 50);
            let remembered: std::collections::BTreeMap<_, _> = list_remembered_qualifications(pool).await.unwrap()
                .into_iter().map(|q| (q.normalized_statement, q.verdict)).collect();
            assert_eq!(remembered.len(), 4);
            assert_eq!(remembered["german b2 certification"], QualificationVerdict::Have);
            assert_eq!(remembered["rust systems experience"], QualificationVerdict::HaveNot);
            let next = crate::evaluation::build_report_with_qualifications(&requirements, &[], &classes,
                &Default::default(), false, &remembered, &Default::default()).unwrap();
            assert_eq!(next["criteria"][0]["qualification"]["source"], "remembered");
            assert_eq!(next["criteria"][0]["status"], "meets");
            assert_eq!(next["criteria"][1]["status"], "misses");
            assert!(next["criteria"][0].get("suggestion").is_none());
            assert!(next["criteria"][1].get("suggestion").is_none());
        }).await;
        pool.close().await;
        admin.execute(format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str()).await.unwrap();
        admin.close().await;
        outcome.expect("Recalculation integration assertions failed");
    }

    #[tokio::test]
    async fn postgres_persistence_migrations_restart_recovery_and_isolation() {
        let Ok(url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; PostgreSQL integration coverage was not run.");
            return;
        };
        let admin_options: PgConnectOptions = url.parse().expect("invalid test admin URL");
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(admin_options.clone())
            .await
            .expect("connect test admin database");
        let database = format!(
            "jobfinder_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        assert!(database.starts_with("jobfinder_test_"));
        admin
            .execute(format!("CREATE DATABASE \"{database}\"").as_str())
            .await
            .expect("create disposable database");
        let target_options = admin_options.database(&database);
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect_with(target_options.clone())
            .await
            .expect("connect disposable database");
        let exercise_pool = pool.clone();
        let exercise_options = target_options.clone();
        let outcome = tokio::spawn(async move {
            // A broken migration ledger is visible as failure. Probe it on a
            // throwaway pool: a failed run keeps the session-level advisory
            // lock, so close that pool (releasing the lock at disconnect)
            // before recovering on the main pool, mirroring how production
            // drops the pool after a migration error.
            {
                let broken = PgPoolOptions::new()
                    .max_connections(1)
                    .connect_with(exercise_options.clone())
                    .await
                    .unwrap();
                broken
                    .execute("CREATE TABLE _sqlx_migrations (version BIGINT)")
                    .await
                    .unwrap();
                assert!(MIGRATOR.run(&broken).await.is_err());
                broken.execute("DROP TABLE _sqlx_migrations").await.unwrap();
                broken.close().await;
            }
            // Removing only this disposable obstruction lets the same
            // embedded migration recover.
            MIGRATOR.run(&exercise_pool).await.unwrap();
            MIGRATOR.run(&exercise_pool).await.unwrap();

            let first = create_evaluation(
                &exercise_pool,
                CreateEvaluationRequest {
                    posting: "immutable posting one".into(),
                    snapshots: vec![snapshot("C:\\source\\cv.bin", &[0, 255, 1])],
                },
            )
            .await
            .unwrap();
            let second = create_evaluation(
                &exercise_pool,
                CreateEvaluationRequest {
                    posting: "posting two".into(),
                    snapshots: vec![snapshot("C:\\source\\notes.md", b"notes")],
                },
            )
            .await
            .unwrap();
            let first_run = append_run_and_set_evaluation(
                &exercise_pool,
                run(&first.id, None),
                "accepted",
                Some(serde_json::json!({"score": 100})),
            )
            .await
            .unwrap();
            let second_run = append_run(&exercise_pool, run(&first.id, Some(first_run.id.clone())))
                .await
                .unwrap();
            assert_eq!(
                second_run.prior_run_id.as_deref(),
                Some(first_run.id.as_str())
            );
            let other_run = append_run(&exercise_pool, run(&second.id, None))
                .await
                .unwrap();
            assert_eq!(
                append_run(&exercise_pool, run(&second.id, Some(first_run.id.clone())))
                    .await
                    .unwrap_err()
                    .code,
                "conflict"
            );
            let mut missing_prior = run(&first.id, Some("9223372036854775807".into()));
            missing_prior.diagnostics.clear();
            assert_eq!(
                append_run(&exercise_pool, missing_prior)
                    .await
                    .unwrap_err()
                    .code,
                "conflict"
            );

            let generation = |expected_documents| DocumentGeneration {
                method: GenerationMethod::Opencode, expected_cv_revision: None,
                prompt: "Generate a supported CV".into(), model: "test".into(), effort: "test".into(),
                duration_ms: 0, report_run_id: Some(first_run.id.clone()), cv_workspace: None,
                library_revision: None,
                expected_documents,
                prompt_build_ms: 0, model_run_ms: 0, normalization_ms: 0,
            };
            let persisted = persist_generated_documents(
                &exercise_pool,
                &first.id,
                vec![GeneratedDocumentInput {
                    kind: "cv".into(),
                    content: "generated CV".into(),
                }],
                false,
                generation(vec![]),
            )
            .await
            .unwrap();
            let edited = save_generated_document(
                &exercise_pool,
                &first.id,
                &persisted[0].id,
                "edited CV".into(),
            )
            .await
            .unwrap();
            assert_eq!(edited.content, "edited CV");
            assert_eq!(
                persist_generated_documents(
                    &exercise_pool,
                    &first.id,
                    vec![GeneratedDocumentInput {
                        kind: "cv".into(),
                        content: "generated CV retry".into(),
                    }],
                    false,
                    generation(vec![]),
                )
                .await
                .unwrap_err()
                .code,
                "conflict"
            );
            let after_conflict = load_evaluation(&exercise_pool, &first.id).await.unwrap();
            assert_eq!(after_conflict.documents[0].content, "edited CV");
            let replaced = persist_generated_documents(
                &exercise_pool,
                &first.id,
                vec![GeneratedDocumentInput {
                    kind: "cv".into(),
                    content: "replacement CV".into(),
                }],
                true,
                generation(vec![(edited.kind.clone(), edited.updated_at.clone())]),
            )
            .await
            .unwrap();
            assert_eq!(replaced[0].generated_content, "replacement CV");
            assert_eq!(replaced[0].content, "replacement CV");
            assert_eq!(
                save_generated_document(
                    &exercise_pool,
                    &second.id,
                    &replaced[0].id,
                    "cross-evaluation edit".into(),
                )
                .await
                .unwrap_err()
                .code,
                "not_found"
            );

            let first_number = id(&first.id).unwrap();
            assert!(
                sqlx::query("UPDATE evaluations SET posting = 'changed' WHERE id = $1")
                    .bind(first_number)
                    .execute(&exercise_pool)
                    .await
                    .is_err()
            );
            assert!(sqlx::query(
                "UPDATE source_snapshots SET content = '\\x00' WHERE evaluation_id = $1"
            )
            .bind(first_number)
            .execute(&exercise_pool)
            .await
            .is_err());
            assert!(
                sqlx::query("UPDATE runs SET prompt = 'changed' WHERE id = $1")
                    .bind(id(&first_run.id).unwrap())
                    .execute(&exercise_pool)
                    .await
                    .is_err()
            );
            assert!(
                sqlx::query("UPDATE diagnostics SET content = '\\x00' WHERE run_id = $1")
                    .bind(id(&first_run.id).unwrap())
                    .execute(&exercise_pool)
                    .await
                    .is_err()
            );

            exercise_pool.close().await;
            let restarted = connect_with_options(exercise_options).await.unwrap();
            let loaded = load_evaluation(&restarted, &first.id).await.unwrap();
            assert_eq!(loaded.posting, "immutable posting one");
            assert_eq!(loaded.snapshots[0].content, vec![0, 255, 1]);
            assert_eq!(loaded.runs.len(), 4);
            assert_eq!(loaded.runs[0].diagnostics[0].content, vec![0, 255, b'\n']);
            assert_eq!(loaded.documents.len(), 1);
            assert_eq!(loaded.documents[0].kind, "cv");
            assert_eq!(loaded.documents[0].generated_content, "replacement CV");
            assert_eq!(loaded.documents[0].content, "replacement CV");
            let reloaded_second = load_evaluation(&restarted, &second.id).await.unwrap();
            assert!(reloaded_second.documents.is_empty());
            delete_evaluation(&restarted, &first.id).await.unwrap();
            assert_eq!(
                load_evaluation(&restarted, &first.id)
                    .await
                    .unwrap_err()
                    .code,
                "not_found"
            );
            let preserved = load_evaluation(&restarted, &second.id).await.unwrap();
            assert_eq!(preserved.posting, "posting two");
            assert_eq!(preserved.runs[0].id, other_run.id);
            assert!(preserved.documents.is_empty());
            restarted.close().await;
        })
        .await;
        pool.close().await;
        admin
            .execute(format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str())
            .await
            .expect("drop only the generated disposable database");
        admin.close().await;
        outcome.expect("PostgreSQL integration assertions failed");
    }
}
