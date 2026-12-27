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
const STALE_GENERATION_MESSAGE: &str = "The accepted report changed during document generation. Reload this Evaluation and generate again; existing documents and edits are preserved.";

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct StorageError {
    pub code: &'static str,
    pub message: &'static str,
}

fn error(code: &'static str, message: &'static str) -> StorageError {
    StorageError { code, message }
}

/// The fixed rejection for a request field outside its allowed values.
pub(crate) fn invalid_request() -> StorageError {
    error("invalid", INVALID_MESSAGE)
}

fn default_run_provider() -> String {
    "jev".into()
}

fn default_run_endpoint() -> String {
    "https://api.typesafe.ai/v1/systemone".into()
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
    #[serde(default = "default_run_provider")]
    pub provider: String,
    #[serde(default = "default_run_endpoint")]
    pub endpoint: String,
    pub effort: String,
    pub lifecycle: String,
    #[serde(default)]
    pub diagnostics: Vec<DiagnosticInput>,
}

#[derive(Clone, Debug, Deserialize)]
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
    /// Document Generator for this generation only; absent uses the default.
    #[serde(default)]
    pub generator: Option<String>,
    #[serde(default)]
    pub short_form: bool,
    #[serde(default)]
    pub document_language: Option<crate::documents::DocumentLanguage>,
    /// Company details the user confirmed for this generation only.
    #[serde(default)]
    pub company: Option<CompanyContext>,
}

/// Company details the user confirmed for one generation (ADR 0011). They
/// live only in that request and its generation Run.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompanyContext {
    pub name: Option<String>,
    pub role: Option<String>,
    /// Completes "{name} ..." or carries a confirmed German posting excerpt.
    pub focus: Option<String>,
    /// Where the focus came from: `posting`, `website`, `user` or `posting_german_excerpt`.
    pub source: Option<String>,
    pub source_url: Option<String>,
}

const SOURCE_URL_MAX: usize = 2048;

/// Normalises the confirmed company details. Values are trimmed and empty ones
/// dropped; anything that could change the Markdown or prompt they are inserted
/// into is rejected with the fixed `invalid` error. Returns `None` when nothing
/// usable remains.
pub fn validate_company_context(
    company: Option<&CompanyContext>,
) -> Result<Option<CompanyContext>, StorageError> {
    let Some(company) = company else {
        return Ok(None);
    };
    let clean = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let invalid = || error("invalid", INVALID_MESSAGE);
    let name = clean(&company.name);
    let role = clean(&company.role);
    let source = clean(&company.source);
    let german_excerpt = source.as_deref() == Some(crate::company::GERMAN_EXCERPT_SOURCE);
    let focus = clean(&company.focus).map(|focus| {
        if german_excerpt {
            return focus;
        }
        focus
            .strip_suffix('.')
            .map(|stripped| stripped.trim_end().to_string())
            .unwrap_or(focus)
    });
    let source_url = clean(&company.source_url);
    if name
        .as_deref()
        .is_some_and(|name| !crate::company::plain_value(name, crate::company::NAME_MAX))
        || role
            .as_deref()
            .is_some_and(|role| !crate::company::plain_value(role, crate::company::ROLE_MAX))
        || focus.as_deref().is_some_and(|focus| {
            if german_excerpt {
                !crate::company::german_excerpt_value(focus)
            } else {
                focus.is_empty() || !crate::company::plain_focus(focus)
            }
        })
        || (german_excerpt && focus.is_none())
        || (!german_excerpt && focus.is_some() && name.is_none())
        || source.as_deref().is_some_and(|source| {
            !matches!(
                source,
                "posting" | "website" | "user" | crate::company::GERMAN_EXCERPT_SOURCE
            )
        })
        || source_url.as_deref().is_some_and(|url| {
            source.as_deref() != Some("website")
                || !crate::company::plain_value(url, SOURCE_URL_MAX)
        })
    {
        return Err(invalid());
    }
    if name.is_none() && role.is_none() && focus.is_none() {
        return Ok(None);
    }
    Ok(Some(CompanyContext {
        name,
        role,
        focus,
        source,
        source_url,
    }))
}

/// Ephemeral direct-tailoring request: posting + source paths, no Evaluation.
/// Returned drafts are never persisted; they are not Generated Documents
/// (which stay provenance-bound to an accepted Evaluation per ADR 0003).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectDocumentsRequest {
    pub posting: String,
    pub paths: Vec<String>,
    pub kinds: Vec<String>,
    /// Document Generator for this generation only; absent uses the default.
    #[serde(default)]
    pub generator: Option<String>,
    #[serde(default)]
    pub short_form: bool,
    #[serde(default)]
    pub document_language: Option<crate::documents::DocumentLanguage>,
    /// Company details the user confirmed for this generation only.
    #[serde(default)]
    pub company: Option<CompanyContext>,
}

pub fn validate_direct_documents_request(
    request: &DirectDocumentsRequest,
) -> Result<Vec<String>, StorageError> {
    validate_submission(&request.posting, request.paths.len())?;
    for path in &request.paths {
        if path.trim().is_empty() || path.len() > 32_768 {
            return Err(error("invalid", INVALID_MESSAGE));
        }
    }
    validate_kinds(&request.kinds)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedDocumentInput {
    pub kind: String,
    pub content: String,
}

/// Direct drafts with what went into them. The explanation is the generation
/// Run's `document_explanation` diagnostic; it is `None` when none was recorded.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectDocuments {
    pub documents: Vec<GeneratedDocumentInput>,
    pub explanation: Option<serde_json::Value>,
}

/// Native-only terminal execution; direct drafts discard its metadata.
/// The attempt carries the provenance of the Document Generator that produced it.
#[derive(Debug)]
pub(crate) struct GenerationAttempt {
    pub result: Result<Vec<GeneratedDocumentInput>, StorageError>,
    pub lifecycle: &'static str,
    pub provider: &'static str,
    pub endpoint: &'static str,
    pub prompt_version: &'static str,
    pub contract_version: &'static str,
    pub prompt: String,
    pub model: String,
    pub effort: String,
    pub diagnostics: Vec<DiagnosticInput>,
    pub duration_ms: i64,
    pub stage_timings: StageTimings,
}

impl GenerationAttempt {
    pub(crate) fn reject(
        &mut self,
        lifecycle: &'static str,
        outcome: &'static str,
        error: StorageError,
    ) {
        self.lifecycle = lifecycle;
        // Failed output may contain arbitrary provider bodies or credentials.
        // Retain only a fixed product-owned diagnostic, never raw failed streams.
        self.diagnostics = vec![DiagnosticInput { kind: "generation_outcome".into(),
            content: serde_json::json!({"outcome": outcome, "code": error.code, "message": error.message}).to_string().into_bytes() }];
        self.result = Err(error);
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageTimings {
    pub prompt_build_ms: i64,
    pub model_run_ms: i64,
    pub normalization_ms: i64,
    pub persistence_ms: i64,
}

#[derive(Debug)]
pub struct CreateEvaluationRequest {
    pub posting: String,
    pub snapshots: Vec<SnapshotInput>,
    pub prepared_paragraphs: Option<Vec<u8>>,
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
    #[serde(skip)]
    pub prepared_paragraphs: Option<Vec<u8>>,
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
    pub prior_run_id: Option<String>,
    pub purpose: String,
    pub duration_ms: Option<i64>,
    pub stage_timings: Option<StageTimings>,
    pub prompt: String,
    pub prompt_version: String,
    pub contract_version: String,
    pub model: String,
    #[serde(default = "default_run_provider")]
    pub provider: String,
    #[serde(default = "default_run_endpoint")]
    pub endpoint: String,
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
    pub generation_run_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum QualificationVerdict {
    Have,
    PartiallyHave,
    HaveNot,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RememberedQualification {
    pub normalized_statement: String,
    pub verdict: QualificationVerdict,
    pub updated_at: String,
}

pub fn normalize_qualification(statement: &str) -> String {
    statement
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn qualification_key(statement: &str) -> Result<String, StorageError> {
    let invalid = || {
        error(
            "invalid",
            "Enter a qualification containing letters or numbers, with at most 8000 input bytes.",
        )
    };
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
        normalized_statement: row.get(0),
        verdict: row.get(1),
        updated_at: row.get(2),
    })
}

pub async fn list_remembered_qualifications(
    pool: &PgPool,
) -> Result<Vec<RememberedQualification>, StorageError> {
    let rows = sqlx::query("SELECT normalized_statement, verdict, updated_at::text FROM remembered_qualifications ORDER BY normalized_statement")
        .fetch_all(pool).await.map_err(operation_error)?;
    Ok(rows
        .into_iter()
        .map(|row| RememberedQualification {
            normalized_statement: row.get(0),
            verdict: row.get(1),
            updated_at: row.get(2),
        })
        .collect())
}

pub async fn delete_remembered_qualification(
    pool: &PgPool,
    statement: &str,
) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM remembered_qualifications WHERE normalized_statement = $1")
        .bind(qualification_key(statement)?)
        .execute(pool)
        .await
        .map_err(operation_error)?;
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

pub(crate) fn validate_kinds(kinds: &[String]) -> Result<Vec<String>, StorageError> {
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
    if request
        .prepared_paragraphs
        .as_ref()
        .is_some_and(|bytes| bytes.len() > crate::sources::MAX_PREPARED_BYTES)
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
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

/// The most diagnostics one Run keeps.
pub(crate) const RUN_DIAGNOSTICS_MAX: usize = 1024;
/// The largest single diagnostic, in bytes.
pub(crate) const DIAGNOSTIC_BYTES_MAX: usize = 16 * 1024 * 1024;
/// The most diagnostic bytes one Run keeps.
pub(crate) const RUN_DIAGNOSTIC_BYTES_MAX: usize = 64 * 1024 * 1024;

pub(crate) fn validate_run_fields(request: &PersistRunRequest) -> Result<(), StorageError> {
    let valid_text = |value: &str, limit: usize| !value.trim().is_empty() && value.len() <= limit;
    // Empty provider/endpoint backfill to the Jev default at insert time;
    // only non-empty values are validated here so legacy callers keep working.
    if !request.provider.is_empty()
        && (request.provider.len() > 64
            || !request
                .provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    if !request.endpoint.is_empty()
        && (request.endpoint.len() > 2048
            || !(request.endpoint == "local"
                || (request.provider == "opencode" && request.endpoint == "unknown")
                || request.endpoint.starts_with("http://")
                || request.endpoint.starts_with("https://")))
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    if !valid_text(&request.prompt, 1024 * 1024)
        || !valid_text(&request.prompt_version, 128)
        || !valid_text(&request.contract_version, 128)
        || !valid_text(&request.model, 256)
        || !valid_text(&request.effort, 128)
        || !matches!(
            request.lifecycle.as_str(),
            "queued" | "running" | "completed" | "failed" | "incomplete" | "cancelled"
        )
        || request.diagnostics.len() > RUN_DIAGNOSTICS_MAX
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
            || diagnostic.content.len() > DIAGNOSTIC_BYTES_MAX
        {
            return Err(error("invalid", INVALID_MESSAGE));
        }
    }
    if total > RUN_DIAGNOSTIC_BYTES_MAX {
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
        "INSERT INTO evaluations (posting, prepared_paragraphs) VALUES ($1, $2) RETURNING id::text, created_at::text",
    )
    .bind(&request.posting)
    .bind(request.prepared_paragraphs.as_deref())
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
        prepared_paragraphs: request.prepared_paragraphs,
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
        let purpose = sqlx::query_scalar::<_, String>(
            "SELECT purpose FROM runs WHERE evaluation_id = $1 AND id = $2",
        )
        .bind(evaluation_id)
        .bind(prior_run_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(operation_error)?;
        if purpose.is_none() {
            return Err(error("conflict", "The prior Run does not belong to this Evaluation. Reload the Evaluation and retry with one of its Runs."));
        }
        if purpose.as_deref() != Some("evaluation") {
            return Err(error("conflict", "Document-generation Runs cannot be retried as Evaluations. Choose an Evaluation Run or generate documents again."));
        }
    }
    Ok(())
}

async fn insert_run(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    evaluation_id: i64,
    prior_run_id: Option<i64>,
    request: PersistRunRequest,
    purpose: &str,
    duration_ms: Option<i64>,
) -> Result<Run, StorageError> {
    let terminal = matches!(
        request.lifecycle.as_str(),
        "completed" | "failed" | "incomplete" | "cancelled"
    );
    let started = request.lifecycle != "queued";
    let provider = if request.provider.trim().is_empty() {
        default_run_provider()
    } else {
        request.provider.clone()
    };
    let endpoint = if request.endpoint.trim().is_empty() {
        default_run_endpoint()
    } else {
        request.endpoint.clone()
    };
    let row = sqlx::query("INSERT INTO runs (evaluation_id, prior_run_id, prompt, prompt_version, contract_version, model, provider, endpoint, effort, lifecycle, started_at, finished_at, purpose, duration_ms) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, CASE WHEN $11 THEN clock_timestamp() END, CASE WHEN $12 THEN clock_timestamp() END, $13, $14) RETURNING id::text, created_at::text, started_at::text, finished_at::text")
        .bind(evaluation_id)
        .bind(prior_run_id)
        .bind(&request.prompt)
        .bind(&request.prompt_version)
        .bind(&request.contract_version)
        .bind(&request.model)
        .bind(&provider)
        .bind(&endpoint)
        .bind(&request.effort)
        .bind(&request.lifecycle)
        .bind(started)
        .bind(terminal)
        .bind(purpose)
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
        prior_run_id: request.prior_run_id,
        purpose: purpose.into(),
        duration_ms,
        stage_timings: None,
        prompt: request.prompt,
        prompt_version: request.prompt_version,
        contract_version: request.contract_version,
        model: request.model,
        provider,
        endpoint,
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
    let run = insert_run(
        &mut transaction,
        evaluation_id,
        prior_run_id,
        request,
        "evaluation",
        None,
    )
    .await?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(run)
}

/// Atomic terminal write: one Run plus its diagnostics and the owning
/// Evaluation lifecycle/accepted report and its producing Run identity commit
/// together, so first acceptance never relies on a historical Run guess.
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
    let run = insert_run(
        &mut transaction,
        evaluation_id,
        prior_run_id,
        request,
        "evaluation",
        None,
    )
    .await?;
    // Only first acceptance selects an engine report. Later retries retain their
    // own Run/diagnostics without rewriting the original or a recalculated report.
    sqlx::query("UPDATE evaluations SET lifecycle = CASE WHEN accepted_report IS NOT NULL THEN 'accepted' ELSE $1 END, accepted_report = COALESCE(accepted_report, $2), accepted_run_id = CASE WHEN accepted_report IS NULL AND $2 IS NOT NULL THEN $4 ELSE accepted_run_id END WHERE id = $3")
        .bind(evaluation_lifecycle)
        .bind(report.map(sqlx::types::Json))
        .bind(evaluation_id)
        .bind(id(&run.id)?)
        .execute(&mut *transaction)
        .await
        .map_err(operation_error)?;
    transaction.commit().await.map_err(operation_error)?;
    Ok(run)
}

/// Shared report/staleness rules and local Run metadata; adapters own atomic writes.
pub(crate) struct PreparedRecalculation {
    pub request: PersistRunRequest,
    pub report: serde_json::Value,
    pub normalization_ms: i64,
    pub prompt_build_ms: i64,
}

pub(crate) fn prepare_recalculation(
    evaluation: &Evaluation,
    prior_run_id: &str,
    confirmations: &[crate::evaluation::Confirmation],
) -> Result<PreparedRecalculation, StorageError> {
    if evaluation.report_run_id.as_deref() != Some(prior_run_id) {
        return Err(error(
            "conflict",
            "The report has changed. Reload this Evaluation before confirming its items.",
        ));
    }
    let prior = evaluation
        .runs
        .iter()
        .find(|run| run.id == prior_run_id)
        .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
    let original = evaluation
        .accepted_report
        .as_ref()
        .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
    let paths = evaluation
        .snapshots
        .iter()
        .map(|s| s.source_path.clone())
        .collect::<Vec<_>>();
    let normalization_started = std::time::Instant::now();
    let report = crate::evaluation::recalculate_report(original, confirmations, &paths)
        .ok_or_else(|| {
            error(
                "invalid",
                "Choose valid qualifications or corrections before recalculating.",
            )
        })?;
    let normalization_ms = normalization_started.elapsed().as_millis() as i64;
    let prompt_started = std::time::Instant::now();
    let request = PersistRunRequest {
        evaluation_id: evaluation.id.clone(), prior_run_id: Some(prior_run_id.into()),
        prompt: format!("Recalculate Run {prior_run_id} from user confirmations; retain weights and use the existing score aggregation."),
        prompt_version: prior.prompt_version.clone(), contract_version: prior.contract_version.clone(),
        model: "jobfinder.local".into(), provider: "local".into(), endpoint: "local".into(),
        effort: "user-confirmation".into(), lifecycle: "completed".into(),
        diagnostics: vec![DiagnosticInput {
            kind: "confirmations".into(),
            content: serde_json::to_vec(confirmations).map_err(|_| error("invalid", INVALID_MESSAGE))?,
        }],
    };
    let prompt_build_ms = prompt_started.elapsed().as_millis() as i64;
    Ok(PreparedRecalculation {
        request,
        report,
        normalization_ms,
        prompt_build_ms,
    })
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
    check_evaluation_link(
        &mut transaction,
        evaluation_number,
        Some(prior_number),
        "FOR UPDATE",
    )
    .await?;
    let evaluation = load_evaluation_on(&mut transaction, evaluation_id).await?;
    let PreparedRecalculation {
        request,
        report,
        normalization_ms,
        prompt_build_ms,
    } = prepare_recalculation(&evaluation, prior_run_id, confirmations)?;
    validate_run(&request)?;
    let persistence_started = std::time::Instant::now();
    let original = evaluation
        .accepted_report
        .as_ref()
        .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
    for confirmation in confirmations {
        let statement = original["criteria"][confirmation.criterion_index]["title"]
            .as_str()
            .ok_or_else(|| error("invalid", INVALID_MESSAGE))?;
        remember_qualification_on(&mut *transaction, statement, confirmation.verdict).await?;
    }
    let run = insert_run(
        &mut transaction,
        evaluation_number,
        Some(prior_number),
        request,
        "evaluation",
        Some(started.elapsed().as_millis() as i64),
    )
    .await?;
    sqlx::query(
        "INSERT INTO recalculated_reports (evaluation_id, run_id, report) VALUES ($1, $2, $3)",
    )
    .bind(evaluation_number)
    .bind(id(&run.id)?)
    .bind(sqlx::types::Json(report))
    .execute(&mut *transaction)
    .await
    .map_err(operation_error)?;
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

fn generation_request(
    evaluation_id: &str,
    report_run_id: &str,
    generation: &GenerationAttempt,
) -> PersistRunRequest {
    PersistRunRequest {
        evaluation_id: evaluation_id.into(),
        prior_run_id: Some(report_run_id.into()),
        prompt: generation.prompt.clone(),
        prompt_version: generation.prompt_version.into(),
        contract_version: generation.contract_version.into(),
        model: generation.model.clone(),
        effort: generation.effort.clone(),
        provider: generation.provider.into(),
        endpoint: generation.endpoint.into(),
        lifecycle: generation.lifecycle.into(),
        diagnostics: generation.diagnostics.clone(),
    }
}

/// Successful acceptance is atomic with documents. Rejections record only the
/// captured attempt, after any failed document transaction has rolled back.
pub(crate) async fn persist_generation(
    pool: &PgPool,
    evaluation_id: &str,
    report_run_id: &str,
    report: &serde_json::Value,
    mut generation: GenerationAttempt,
    replace_existing: bool,
) -> Result<Vec<GeneratedDocument>, StorageError> {
    let result = match &generation.result {
        Ok(_) => {
            persist_generated_documents(
                pool,
                evaluation_id,
                report_run_id,
                report,
                &generation,
                replace_existing,
            )
            .await
        }
        Err(error) => Err(error.clone()),
    };
    if let Err(error) = &result {
        if error.code == "unconfirmed_commit" {
            // PostgreSQL may already have accepted the completed Run/documents.
            // Do not invent a second terminal outcome after a lost acknowledgement.
            return Err(StorageError {
                code: "unavailable",
                message: OPERATION_MESSAGE,
            });
        }
        if generation.result.is_ok() {
            let outcome = if error.message == STALE_GENERATION_MESSAGE {
                "stale_report"
            } else if error.code == "document_exists" {
                "document_exists"
            } else {
                "persistence_failed"
            };
            generation.reject("failed", outcome, error.clone());
        }
        persist_generation_outcome(pool, evaluation_id, report_run_id, &generation).await?;
    }
    result
}

async fn persist_generation_outcome(
    pool: &PgPool,
    evaluation_id: &str,
    report_run_id: &str,
    generation: &GenerationAttempt,
) -> Result<(), StorageError> {
    let started = std::time::Instant::now();
    let request = generation_request(evaluation_id, report_run_id, generation);
    let (evaluation_id, prior_run_id) = validate_run(&request)?;
    let mut transaction = pool.begin().await.map_err(operation_error)?;
    check_evaluation_link(&mut transaction, evaluation_id, prior_run_id, "FOR UPDATE").await?;
    let run = insert_run(
        &mut transaction,
        evaluation_id,
        prior_run_id,
        request,
        "document_generation",
        Some(generation.duration_ms),
    )
    .await?;
    sqlx::query("INSERT INTO run_stage_timings (run_id, prompt_build_ms, model_run_ms, normalization_ms, persistence_ms) VALUES ($1, $2, $3, $4, $5)")
        .bind(id(&run.id)?).bind(generation.stage_timings.prompt_build_ms).bind(generation.stage_timings.model_run_ms)
        .bind(generation.stage_timings.normalization_ms).bind(started.elapsed().as_millis() as i64)
        .execute(&mut *transaction).await.map_err(operation_error)?;
    transaction.commit().await.map_err(operation_error)
}

pub(crate) async fn persist_generated_documents(
    pool: &PgPool,
    evaluation_id: &str,
    report_run_id: &str,
    report: &serde_json::Value,
    generation: &GenerationAttempt,
    replace_existing: bool,
) -> Result<Vec<GeneratedDocument>, StorageError> {
    let persistence_started = std::time::Instant::now();
    let documents = generation.result.as_ref().map_err(Clone::clone)?;
    let request = generation_request(evaluation_id, report_run_id, generation);
    let (evaluation_id, prior_run_id) = validate_run(&request)?;
    let kinds = validate_document_inputs(documents)?;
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
    // Read AFTER acquiring the Evaluation lock: a recalculation that committed
    // while this writer waited must be visible, not the locking statement's snapshot.
    let selected = sqlx::query(
        "SELECT run_id, report FROM current_evaluation_reports WHERE evaluation_id = $1",
    )
    .bind(evaluation_id)
    .fetch_one(&mut *transaction)
    .await
    .map_err(operation_error)?;
    if selected.get::<Option<i64>, _>(0) != prior_run_id
        || selected.get::<Option<serde_json::Value>, _>(1).as_ref() != Some(report)
    {
        return Err(error("conflict", STALE_GENERATION_MESSAGE));
    }
    let report_run = sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM runs WHERE evaluation_id = $1 AND id = $2 AND purpose = 'evaluation' AND lifecycle = 'completed')")
        .bind(evaluation_id).bind(prior_run_id).fetch_one(&mut *transaction).await.map_err(operation_error)?;
    if !report_run {
        return Err(error("conflict", "The accepted report's producing Run is unavailable. Reload local history and choose an accepted Evaluation with its producing Run."));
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
        return Err(error("document_exists", DOCUMENT_EXISTS_MESSAGE));
    }
    let run = insert_run(
        &mut transaction,
        evaluation_id,
        prior_run_id,
        request,
        "document_generation",
        Some(generation.duration_ms),
    )
    .await?;
    let generation_run_id = id(&run.id)?;
    let mut persisted = Vec::with_capacity(documents.len());
    for document in documents {
        let row = sqlx::query("INSERT INTO generated_documents (evaluation_id, kind, generated_content, content, generation_run_id) VALUES ($1, $2, $3, $3, $4) ON CONFLICT (evaluation_id, kind) DO UPDATE SET generated_content = EXCLUDED.generated_content, content = EXCLUDED.content, generation_run_id = EXCLUDED.generation_run_id, updated_at = clock_timestamp() RETURNING id::text, kind, generated_content, content, updated_at::text, generation_run_id::text")
            .bind(evaluation_id)
            .bind(&document.kind)
            .bind(&document.content)
            .bind(generation_run_id)
            .fetch_one(&mut *transaction)
            .await
            .map_err(operation_error)?;
        persisted.push(GeneratedDocument {
            id: row.get(0),
            kind: row.get(1),
            generated_content: row.get(2),
            content: row.get(3),
            updated_at: row.get(4),
            generation_run_id: row.get(5),
        });
    }
    sqlx::query("INSERT INTO run_stage_timings (run_id, prompt_build_ms, model_run_ms, normalization_ms, persistence_ms) VALUES ($1, $2, $3, $4, $5)")
        .bind(generation_run_id).bind(generation.stage_timings.prompt_build_ms).bind(generation.stage_timings.model_run_ms)
        .bind(generation.stage_timings.normalization_ms).bind(persistence_started.elapsed().as_millis() as i64)
        .execute(&mut *transaction).await.map_err(operation_error)?;
    transaction.commit().await.map_err(|failure| {
        match &failure {
            // A server-reported rejection, including query_canceled (57014),
            // confirms rollback. Connection/shutdown errors and missing responses
            // leave acceptance unknown. This internal code never crosses IPC.
            sqlx::Error::Database(database)
                if database.code().is_some_and(|code| {
                    !code.starts_with("08") && (!code.starts_with("57") || code == "57014")
                }) =>
            {
                operation_error(failure)
            }
            _ => error("unconfirmed_commit", OPERATION_MESSAGE),
        }
    })?;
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
    let row = sqlx::query("UPDATE generated_documents SET content = $1, updated_at = clock_timestamp() WHERE id = $2 AND evaluation_id = $3 RETURNING id::text, kind, generated_content, content, updated_at::text, generation_run_id::text")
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
        generation_run_id: row.get(5),
    })
}

pub async fn load_evaluation(
    pool: &PgPool,
    evaluation_id: &str,
) -> Result<Evaluation, StorageError> {
    let mut connection = pool.acquire().await.map_err(operation_error)?;
    load_evaluation_on(&mut connection, evaluation_id).await
}

/// Read a sealed report for diagnostics without substituting later Confirmations.
#[allow(dead_code)] // Used by the opt-in recall example, not the desktop IPC.
pub async fn load_run_report(
    pool: &PgPool,
    evaluation_id: &str,
    run_id: &str,
) -> Result<Option<serde_json::Value>, StorageError> {
    let row = sqlx::query("SELECT COALESCE(c.report, CASE WHEN r.id = COALESCE(e.accepted_run_id, (SELECT id FROM runs WHERE evaluation_id = e.id AND purpose = 'evaluation' AND lifecycle = 'completed' ORDER BY created_at, id LIMIT 1)) THEN e.accepted_report END) FROM runs r JOIN evaluations e ON e.id = r.evaluation_id LEFT JOIN recalculated_reports c ON c.run_id = r.id WHERE r.evaluation_id = $1 AND r.id = $2")
        .bind(id(evaluation_id)?).bind(id(run_id)?).fetch_optional(pool).await.map_err(operation_error)?
        .ok_or_else(|| error("not_found", "The requested Run does not belong to this Evaluation."))?;
    Ok(row.get(0))
}

async fn load_evaluation_on(
    connection: &mut sqlx::PgConnection,
    evaluation_id: &str,
) -> Result<Evaluation, StorageError> {
    let evaluation_id = id(evaluation_id)?;
    let row = sqlx::query("SELECT e.id::text, posting, lifecycle, c.report, created_at::text, c.run_id::text, prepared_paragraphs FROM evaluations e JOIN current_evaluation_reports c ON c.evaluation_id = e.id WHERE e.id = $1")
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
    let run_rows = sqlx::query("SELECT r.id, r.id::text, prior_run_id::text, prompt, prompt_version, contract_version, model, provider, endpoint, effort, lifecycle, created_at::text, started_at::text, finished_at::text, purpose, duration_ms, t.prompt_build_ms, t.model_run_ms, t.normalization_ms, t.persistence_ms FROM runs r LEFT JOIN run_stage_timings t ON t.run_id = r.id WHERE evaluation_id = $1 ORDER BY r.created_at, r.id")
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
            prior_run_id: run_row.get(2),
            purpose: run_row.get(14),
            duration_ms: run_row.get(15),
            stage_timings: run_row
                .get::<Option<i64>, _>(16)
                .map(|prompt_build_ms| StageTimings {
                    prompt_build_ms,
                    model_run_ms: run_row.get(17),
                    normalization_ms: run_row.get(18),
                    persistence_ms: run_row.get(19),
                }),
            prompt: run_row.get(3),
            prompt_version: run_row.get(4),
            contract_version: run_row.get(5),
            model: run_row.get(6),
            provider: run_row
                .try_get(7)
                .unwrap_or_else(|_| default_run_provider()),
            endpoint: run_row
                .try_get(8)
                .unwrap_or_else(|_| default_run_endpoint()),
            effort: run_row.get(9),
            lifecycle: run_row.get(10),
            created_at: run_row.get(11),
            started_at: run_row.get(12),
            finished_at: run_row.get(13),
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
    let document_rows = sqlx::query("SELECT id::text, kind, generated_content, content, updated_at::text, generation_run_id::text FROM generated_documents WHERE evaluation_id = $1 ORDER BY kind")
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
        prepared_paragraphs: row.get(6),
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
                generation_run_id: document.get(5),
            })
            .collect(),
    })
}

pub async fn list_evaluations(
    pool: &PgPool,
    search: &str,
) -> Result<Vec<EvaluationHistory>, StorageError> {
    if search.len() > 4000 {
        return Err(error(
            "invalid",
            "Keep the history search within 1000 characters.",
        ));
    }
    let rows = sqlx::query("SELECT e.id::text, LEFT(SPLIT_PART(posting, E'\\n', 1), 240), lifecycle, (c.report ->> 'score')::integer, c.report ->> 'recommendation', created_at::text FROM evaluations e JOIN current_evaluation_reports c ON c.evaluation_id = e.id WHERE strpos(lower(posting), lower($1)) > 0 ORDER BY created_at DESC, e.id DESC LIMIT 100")
        .bind(search.trim())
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

pub async fn clear_evaluations(pool: &PgPool) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM evaluations")
        .execute(pool)
        .await
        .map_err(operation_error)?;
    Ok(())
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

    #[test]
    fn embedded_history_retains_applied_cv_migrations() {
        // The cv branch already shipped these migrations to the shared local database.
        // Retain their versions and exact bytes when switching branches.
        for (version, checksum) in [
            (202609300008, "640533e4b08a71c07037b44828cb44a51db23be80c097a257b378df5f0afb383c2eba77748158e1b825c22f20b5eb6ff"),
            (202610010009, "cad6e6f25b37d95b1a1e216b73aa2c41740dcaf44b626198526386393bf4c8f30b1acf71162e723ff3f10ab1a2d37b51"),
        ] {
            let migration = MIGRATOR.iter().find(|migration| migration.version == version)
                .unwrap_or_else(|| panic!("previously applied migration {version} is missing"));
            let actual: String = migration.checksum.iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(actual, checksum, "previously applied migration {version} was modified");
        }
    }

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
            provider: "jev".into(),
            endpoint: "https://api.typesafe.ai/v1/systemone".into(),
            effort: "medium".into(),
            lifecycle: "completed".into(),
            diagnostics: vec![DiagnosticInput {
                kind: "raw".into(),
                content: vec![0, 255, b'\n'],
            }],
        }
    }

    fn generation(documents: Vec<GeneratedDocumentInput>) -> GenerationAttempt {
        GenerationAttempt {
            result: Ok(documents),
            lifecycle: "completed",
            provider: "opencode",
            endpoint: "unknown",
            prompt_version: crate::opencode::DOCUMENTS_PROMPT_VERSION,
            contract_version: crate::opencode::CONTRACT_VERSION,
            prompt: "Frozen document fixture".into(),
            model: "fixture-model".into(),
            effort: "inherited".into(),
            diagnostics: vec![DiagnosticInput {
                kind: "stdout".into(),
                content: b"fixture".to_vec(),
            }],
            duration_ms: 12,
            stage_timings: StageTimings {
                prompt_build_ms: 1,
                model_run_ms: 10,
                normalization_ms: 1,
                persistence_ms: 0,
            },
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
    fn run_provenance_defaults_to_jev_and_rejects_bad_transport() {
        // Legacy IPC payloads without provider/endpoint keep working and stamp Jev.
        let legacy = serde_json::json!({
            "evaluationId": "1", "prompt": "p", "promptVersion": "v",
            "contractVersion": "c", "model": "m", "effort": "e", "lifecycle": "completed",
        });
        let request: PersistRunRequest = serde_json::from_value(legacy).unwrap();
        assert_eq!(request.provider, "jev");
        assert_eq!(request.endpoint, "https://api.typesafe.ai/v1/systemone");
        assert!(validate_run_fields(&request).is_ok());
        let mut bad = run("1", None);
        bad.provider = "bad provider!".into();
        assert_eq!(validate_run_fields(&bad).unwrap_err().code, "invalid");
        bad.provider = "custom".into();
        bad.endpoint = "ftp://example.com/x".into();
        assert_eq!(validate_run_fields(&bad).unwrap_err().code, "invalid");
    }

    #[test]
    fn generated_document_requests_and_edits_are_bounded_and_redacted() {
        let request = GenerateDocumentsRequest {
            short_form: false,
            document_language: None,
            evaluation_id: "1".into(),
            kinds: vec!["cv".into(), "cv".into(), "cover_letter".into()],
            replace_existing: false,
            generator: None,
            company: None,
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

    #[test]
    fn direct_document_requests_are_bounded_without_an_evaluation() {
        let request = DirectDocumentsRequest {
            short_form: false,
            document_language: None,
            posting: "Junior frontend posting".into(),
            paths: vec![r"C:\career\cv.md".into()],
            kinds: vec!["cv".into(), "cv".into(), "cover_letter".into()],
            generator: None,
            company: None,
        };
        // Direct requests carry no evaluation id; kinds still dedupe.
        assert_eq!(
            validate_direct_documents_request(&request).unwrap(),
            vec!["cv", "cover_letter"]
        );
        let empty_posting = DirectDocumentsRequest {
            posting: "  ".into(),
            ..request.clone()
        };
        assert_eq!(
            validate_direct_documents_request(&empty_posting)
                .unwrap_err()
                .code,
            "invalid"
        );
        let bad_kind = DirectDocumentsRequest {
            kinds: vec!["letter-SECRET".into()],
            ..request.clone()
        };
        assert_eq!(
            validate_direct_documents_request(&bad_kind)
                .unwrap_err()
                .code,
            "invalid"
        );
        let bad_path = DirectDocumentsRequest {
            paths: vec![" ".into()],
            ..request.clone()
        };
        assert_eq!(
            validate_direct_documents_request(&bad_path)
                .unwrap_err()
                .code,
            "invalid"
        );
    }

    fn company(
        name: Option<&str>,
        role: Option<&str>,
        focus: Option<&str>,
        source: Option<&str>,
        source_url: Option<&str>,
    ) -> CompanyContext {
        CompanyContext {
            name: name.map(str::to_string),
            role: role.map(str::to_string),
            focus: focus.map(str::to_string),
            source: source.map(str::to_string),
            source_url: source_url.map(str::to_string),
        }
    }

    #[test]
    fn confirmed_company_details_are_normalised_or_rejected_as_invalid() {
        assert_eq!(validate_company_context(None).unwrap(), None);
        // Trimmed, empty values dropped, one trailing period removed.
        assert_eq!(
            validate_company_context(Some(&company(
                Some("  Contoso "),
                Some(" Data Engineer "),
                Some(" builds analytics for retailers. "),
                Some("posting"),
                Some(" "),
            )))
            .unwrap(),
            Some(company(
                Some("Contoso"),
                Some("Data Engineer"),
                Some("builds analytics for retailers"),
                Some("posting"),
                None,
            ))
        );
        // Nothing usable left is the same as no company details.
        assert_eq!(
            validate_company_context(Some(&company(Some(" "), Some(""), None, None, None)))
                .unwrap(),
            None
        );
        let accepted = [
            company(Some("Contoso"), None, None, None, None),
            company(None, Some("Data Engineer"), None, None, None),
            company(Some("1&1 Versatel"), Some("SRE"), None, None, None),
            company(
                Some("Contoso"),
                None,
                Some("weaves carpets"),
                Some("user"),
                None,
            ),
            company(
                Some("Contoso"),
                None,
                Some("is a retailer"),
                Some("website"),
                Some("https://contoso.example/about"),
            ),
            company(
                Some(&"a".repeat(120)),
                Some(&"r".repeat(120)),
                Some(&"f".repeat(200)),
                None,
                None,
            ),
        ];
        for value in accepted {
            assert!(validate_company_context(Some(&value)).is_ok(), "{value:?}");
        }
        let rejected = [
            company(Some(&"a".repeat(121)), None, None, None, None),
            company(None, Some(&"r".repeat(121)), None, None, None),
            company(Some("Contoso"), None, Some(&"f".repeat(201)), None, None),
            company(Some("Con\ntoso"), None, None, None, None),
            company(Some("Contoso"), Some("Data\u{7}Engineer"), None, None, None),
            company(Some("<b>Contoso"), None, None, None, None),
            company(Some("Contoso [x]"), None, None, None, None),
            company(Some("Contoso | Jobs"), None, None, None, None),
            company(Some("Contoso"), Some("*Lead*"), None, None, None),
            company(Some("Contoso `x`"), None, None, None, None),
            company(Some("-Contoso"), None, None, None, None),
            company(Some("Contoso"), None, Some("We build tools"), None, None),
            company(
                Some("Contoso"),
                None,
                Some("our tools are good"),
                None,
                None,
            ),
            company(Some("Contoso"), None, Some("I build tools"), None, None),
            company(
                Some("Contoso"),
                None,
                Some("sells at http://x.example"),
                None,
                None,
            ),
            company(
                Some("Contoso"),
                None,
                Some("sells at www.x.example"),
                None,
                None,
            ),
            company(
                None,
                Some("Data Engineer"),
                Some("builds analytics"),
                None,
                None,
            ),
            company(
                Some("Contoso"),
                None,
                Some("builds analytics"),
                Some("search"),
                None,
            ),
            company(
                Some("Contoso"),
                None,
                Some("builds analytics"),
                Some("user"),
                Some("https://contoso.example"),
            ),
            company(
                Some("Contoso"),
                None,
                Some("is a retailer"),
                Some("website"),
                Some(&format!("https://contoso.example/{}", "a".repeat(2048))),
            ),
        ];
        for value in rejected {
            let error = validate_company_context(Some(&value)).unwrap_err();
            assert_eq!(
                (error.code, error.message),
                ("invalid", INVALID_MESSAGE),
                "{value:?}"
            );
        }
        // "we" only counts as a whole first word.
        assert!(validate_company_context(Some(&company(
            Some("Contoso"),
            None,
            Some("weaves carpets"),
            None,
            None
        )))
        .is_ok());
    }

    #[test]
    fn company_details_are_optional_camel_case_and_closed() {
        let request: DirectDocumentsRequest = serde_json::from_value(serde_json::json!({
            "posting": "Posting", "paths": [], "kinds": ["cv"]
        }))
        .unwrap();
        assert_eq!(request.company, None);
        let request: GenerateDocumentsRequest = serde_json::from_value(serde_json::json!({
            "evaluationId": "1", "kinds": ["cover_letter"], "replaceExisting": false,
            "company": { "name": "Contoso", "sourceUrl": "https://contoso.example" }
        }))
        .unwrap();
        assert_eq!(
            request.company.unwrap().source_url.as_deref(),
            Some("https://contoso.example")
        );
        assert!(serde_json::from_value::<CompanyContext>(
            serde_json::json!({ "name": "Contoso", "industry": "retail" })
        )
        .is_err());
    }

    #[tokio::test]
    async fn postgres_remembered_qualifications_latest_wins_and_delete() {
        let Ok(url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; remembered qualification integration coverage was not run.");
            return;
        };
        let options: PgConnectOptions = url.parse().unwrap();
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        let database = format!(
            "jobfinder_qualifications_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        admin
            .execute(format!("CREATE DATABASE \"{database}\"").as_str())
            .await
            .unwrap();
        let pool = connect_with_options(options.database(&database))
            .await
            .unwrap();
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
        admin
            .execute(format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str())
            .await
            .unwrap();
        admin.close().await;
        outcome.expect("Remembered qualification integration assertions failed");
    }

    #[tokio::test]
    async fn postgres_generation_runs_record_the_attempt_provenance() {
        let Ok(url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
            eprintln!("SKIP: JOBFINDER_TEST_DATABASE_URL is not set; generation provenance integration coverage was not run.");
            return;
        };
        let options: PgConnectOptions = url.parse().unwrap();
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        let database = format!(
            "jobfinder_provenance_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        admin
            .execute(format!("CREATE DATABASE \"{database}\"").as_str())
            .await
            .unwrap();
        let pool = connect_with_options(options.database(&database))
            .await
            .unwrap();
        let exercise_pool = pool.clone();
        let outcome = tokio::spawn(async move {
            let report = serde_json::json!({"score": 100});
            let evaluation = create_evaluation(
                &exercise_pool,
                CreateEvaluationRequest {
                    posting: "provenance posting".into(),
                    snapshots: vec![snapshot("cv.md", b"cv")],
                    prepared_paragraphs: None,
                },
            )
            .await
            .unwrap();
            let report_run = append_run_and_set_evaluation(
                &exercise_pool,
                run(&evaluation.id, None),
                "accepted",
                Some(report.clone()),
            )
            .await
            .unwrap();
            let local = |documents| GenerationAttempt {
                provider: "local",
                endpoint: "local",
                prompt_version: "documents.algorithm.v1",
                contract_version: "jobfinder.run.v1",
                model: "jobfinder.algorithm".into(),
                effort: "deterministic".into(),
                ..generation(documents)
            };
            let documents = persist_generation(
                &exercise_pool,
                &evaluation.id,
                &report_run.id,
                &report,
                local(vec![GeneratedDocumentInput {
                    kind: "cv".into(),
                    content: "local CV".into(),
                }]),
                false,
            )
            .await
            .unwrap();
            let mut failed = local(vec![]);
            failed.reject(
                "failed",
                "failed",
                error("primary_cv_not_english", "fixed message"),
            );
            assert_eq!(
                persist_generation(
                    &exercise_pool,
                    &evaluation.id,
                    &report_run.id,
                    &report,
                    failed,
                    true,
                )
                .await
                .unwrap_err()
                .code,
                "primary_cv_not_english"
            );
            let loaded = load_evaluation(&exercise_pool, &evaluation.id)
                .await
                .unwrap();
            let generation_runs: Vec<_> = loaded
                .runs
                .iter()
                .filter(|run| run.purpose == "document_generation")
                .collect();
            assert_eq!(generation_runs.len(), 2);
            for run in &generation_runs {
                assert_eq!(
                    (
                        run.provider.as_str(),
                        run.endpoint.as_str(),
                        run.prompt_version.as_str(),
                        run.contract_version.as_str(),
                        run.model.as_str(),
                        run.effort.as_str(),
                    ),
                    (
                        "local",
                        "local",
                        "documents.algorithm.v1",
                        "jobfinder.run.v1",
                        "jobfinder.algorithm",
                        "deterministic",
                    )
                );
            }
            let completed = generation_runs
                .iter()
                .find(|run| run.lifecycle == "completed")
                .unwrap();
            assert_eq!(
                documents[0].generation_run_id.as_deref(),
                Some(completed.id.as_str())
            );
            let failed = generation_runs
                .iter()
                .find(|run| run.lifecycle == "failed")
                .unwrap();
            assert_eq!(failed.diagnostics.len(), 1);
            assert_eq!(failed.diagnostics[0].kind, "generation_outcome");
        })
        .await;
        pool.close().await;
        admin
            .execute(format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str())
            .await
            .unwrap();
        admin.close().await;
        outcome.expect("Generation provenance integration assertions failed");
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
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        let database = format!(
            "jobfinder_recalculate_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        admin
            .execute(format!("CREATE DATABASE \"{database}\"").as_str())
            .await
            .unwrap();
        let pool = connect_with_options(options.database(&database))
            .await
            .unwrap();
        let exercise_pool = pool.clone();
        let outcome = tokio::spawn(async move {
            let pool = &exercise_pool;
            let evaluation = create_evaluation(pool, CreateEvaluationRequest {
                posting: "German B2\nRust systems".into(), snapshots: vec![snapshot("cv.md", b"career")], prepared_paragraphs: None,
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
            assert_eq!(list_evaluations(pool, "").await.unwrap()[0].score, Some(80));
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
            assert!(list_evaluations(pool, "").await.unwrap().is_empty());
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
            let rephrased = create_evaluation(pool, CreateEvaluationRequest { posting: posting.into(), snapshots: vec![], prepared_paragraphs: None }).await.unwrap();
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
        admin
            .execute(format!("DROP DATABASE \"{database}\" WITH (FORCE)").as_str())
            .await
            .unwrap();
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
                    prepared_paragraphs: None,
                },
            )
            .await
            .unwrap();
            let second = create_evaluation(
                &exercise_pool,
                CreateEvaluationRequest {
                    posting: "posting two".into(),
                    snapshots: vec![snapshot("C:\\source\\notes.md", b"notes")],
                    prepared_paragraphs: None,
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

            let persisted = persist_generated_documents(
                &exercise_pool,
                &first.id,
                &first_run.id,
                &serde_json::json!({"score": 100}),
                &generation(vec![GeneratedDocumentInput {
                    kind: "cv".into(),
                    content: "generated CV".into(),
                }]),
                false,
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
                    &first_run.id,
                    &serde_json::json!({"score": 100}),
                    &generation(vec![GeneratedDocumentInput {
                        kind: "cv".into(),
                        content: "generated CV retry".into(),
                    }]),
                    false,
                )
                .await
                .unwrap_err()
                .code,
                "document_exists"
            );
            let after_conflict = load_evaluation(&exercise_pool, &first.id).await.unwrap();
            assert_eq!(after_conflict.documents[0].content, "edited CV");
            let replaced = persist_generated_documents(
                &exercise_pool,
                &first.id,
                &first_run.id,
                &serde_json::json!({"score": 100}),
                &generation(vec![GeneratedDocumentInput {
                    kind: "cv".into(),
                    content: "replacement CV".into(),
                }]),
                true,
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
            let generation_id = id(replaced[0].generation_run_id.as_deref().unwrap()).unwrap();
            for query in [
                "UPDATE runs SET purpose = 'evaluation' WHERE id = $1",
                "UPDATE runs SET duration_ms = duration_ms + 1 WHERE id = $1",
                "UPDATE run_stage_timings SET model_run_ms = model_run_ms + 1 WHERE run_id = $1",
                "INSERT INTO run_stage_timings (run_id, prompt_build_ms, model_run_ms, normalization_ms, persistence_ms) VALUES ($1, 0, 0, 0, 0)",
            ] {
                assert!(sqlx::query(query).bind(generation_id).execute(&exercise_pool).await.is_err(), "generation history/timings must remain immutable: {query}");
            }
            for query in [
                "UPDATE generated_documents SET generated_content = 'unbound replacement' WHERE id = $1",
                "UPDATE generated_documents SET generation_run_id = NULL WHERE id = $1",
            ] {
                assert!(sqlx::query(query).bind(id(&replaced[0].id).unwrap()).execute(&exercise_pool).await.is_err(), "replacement protections must remain intact: {query}");
            }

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
            let older = create_evaluation(&restarted, CreateEvaluationRequest {
                posting: "Old role\nRust 100% _literal".into(),
                snapshots: vec![snapshot("cv.md", b"frozen source")],
                prepared_paragraphs: None,
            }).await.unwrap();
            restarted.execute("INSERT INTO evaluations (posting) SELECT 'Newer posting ' || n FROM generate_series(1, 105) n").await.unwrap();
            assert_eq!(list_evaluations(&restarted, "").await.unwrap().len(), 100);
            assert_eq!(list_evaluations(&restarted, "  RUST 100% _literal  ").await.unwrap()[0].id, older.id);
            assert!(list_evaluations(&restarted, "%' OR true --").await.unwrap().is_empty());
            assert!(list_evaluations(&restarted, "no such posting").await.unwrap().is_empty());
            let remembered = remember_qualification(&restarted, "Rust", QualificationVerdict::Have).await.unwrap();
            clear_evaluations(&restarted).await.unwrap();
            assert!(list_evaluations(&restarted, "").await.unwrap().is_empty());
            for table in ["evaluations", "source_snapshots", "runs", "diagnostics", "generated_documents", "recalculated_reports", "run_stage_timings"] {
                let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
                    .fetch_one(&restarted).await.unwrap();
                assert_eq!(count, 0, "{table} should be cleared through cascades");
            }
            assert_eq!(list_remembered_qualifications(&restarted).await.unwrap(), vec![remembered]);
            clear_evaluations(&restarted).await.unwrap();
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
