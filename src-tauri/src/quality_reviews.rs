use crate::{
    setup::{display_path, path_within, Config},
    storage::{self, Evaluation, GeneratedDocument, Run},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

const RECORD_SCHEMA: &str = "jobfinder.quality-review.v1";
const RECORD_MARKER_START: &str = "<!-- jobfinder-quality-review: ";
const RECORD_MARKER_END: &str = " -->";
const INDEX_BLOCK_START: &str = "<!-- jobfinder-quality-reviews-index:start -->";
const INDEX_BLOCK_END: &str = "<!-- jobfinder-quality-reviews-index:end -->";
const DIRECTORY_MESSAGE: &str = "Quality Review storage is unavailable. Confirm that the saved repository is an accessible local directory, then preview again.";
const INVALID_MESSAGE: &str = "The Quality Review request is invalid. Review the selected target and assessment fields, then preview again.";
const PROVENANCE_MESSAGE: &str = "This Quality Review needs exact retained Run provenance. Reload the Evaluation and use a newly generated, provenance-complete target.";
const CHANGED_MESSAGE: &str = "The saved configuration or reviewed target changed after preview. No Quality Review was written; preview it again.";
const WRITE_MESSAGE: &str = "The Quality Review could not be written safely. No existing record was replaced; check the saved repository and preview again.";

#[derive(Debug, Serialize)]
pub struct QualityReviewError {
    pub code: &'static str,
    pub message: &'static str,
}

fn error(code: &'static str, message: &'static str) -> QualityReviewError {
    QualityReviewError { code, message }
}

pub fn configuration_error() -> QualityReviewError {
    error(
        "configuration",
        "Save valid local settings before preparing a Quality Review.",
    )
}

pub fn storage_error(value: storage::StorageError) -> QualityReviewError {
    match value.code {
        "not_found" => error(
            "not_found",
            "The requested Quality Review target was not found. Reload local history and preview again.",
        ),
        "conflict" => error("conflict", PROVENANCE_MESSAGE),
        _ => error("unavailable", DIRECTORY_MESSAGE),
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QualityReviewRequest {
    pub evaluation_id: String,
    pub target: QualityReviewTarget,
    pub factuality: u8,
    pub evidence_support: u8,
    pub job_relevance: u8,
    pub usability: u8,
    pub verdict: String,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum QualityReviewTarget {
    Evaluation,
    GeneratedDocument { document_id: String },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityReviewPreview {
    pub preview_id: String,
    pub record_path: String,
    pub index_path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityReviewConfirmation {
    pub record_path: String,
    pub index_path: String,
    pub index_updated: bool,
}

#[derive(Clone)]
struct ReviewPaths {
    repository: PathBuf,
    docs: PathBuf,
    directory: PathBuf,
    index: PathBuf,
}

#[derive(Clone, PartialEq)]
enum TargetBinding {
    Evaluation {
        accepted_run_id: String,
        accepted_report: serde_json::Value,
    },
    GeneratedDocument {
        document_id: String,
        kind: String,
        generated_content: String,
        content: String,
        updated_at: String,
        generation_run_id: String,
    },
}

#[derive(Clone)]
pub struct PendingQualityReview {
    config: Config,
    request: QualityReviewRequest,
    binding: TargetBinding,
    paths: ReviewPaths,
    record_name: String,
    created_at: String,
    created_unix_ms: u64,
    counter: u64,
}

#[derive(Default)]
pub struct PendingQualityReviews {
    counter: AtomicU64,
    values: Mutex<HashMap<String, PendingQualityReview>>,
}

impl PendingQualityReviews {
    fn preview_for(
        &self,
        config: &Config,
        evaluation: &Evaluation,
        request: QualityReviewRequest,
    ) -> Result<QualityReviewPreview, QualityReviewError> {
        let counter = self.counter.fetch_add(1, Ordering::Relaxed) + 1;
        let (created_at, created_unix_ms) = review_timestamp()?;
        let pending = prepare_preview(
            config,
            evaluation,
            request,
            created_at,
            created_unix_ms,
            counter,
        )?;
        let preview_id = format!("quality-review-{created_unix_ms}-{counter}");
        let preview = QualityReviewPreview {
            preview_id: preview_id.clone(),
            record_path: display_path(&pending.paths.directory.join(&pending.record_name)),
            index_path: display_path(&pending.paths.index),
        };
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(preview_id, pending);
        Ok(preview)
    }

    pub fn take(&self, preview_id: &str) -> Result<PendingQualityReview, QualityReviewError> {
        if preview_id.len() > 128
            || !preview_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(error("invalid", INVALID_MESSAGE));
        }
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(preview_id)
            .ok_or_else(|| {
                error(
                    "not_found",
                    "That Quality Review preview is no longer available. Preview the current target again before writing.",
                )
            })
    }
}

pub async fn preview(
    previews: &PendingQualityReviews,
    config: &Config,
    pool: &sqlx::PgPool,
    request: QualityReviewRequest,
) -> Result<QualityReviewPreview, QualityReviewError> {
    let evaluation = storage::load_evaluation(pool, &request.evaluation_id)
        .await
        .map_err(storage_error)?;
    previews.preview_for(config, &evaluation, request)
}

pub async fn confirm(
    config: &Config,
    pool: &sqlx::PgPool,
    pending: PendingQualityReview,
) -> Result<QualityReviewConfirmation, QualityReviewError> {
    let evaluation = storage::load_evaluation(pool, &pending.request.evaluation_id)
        .await
        .map_err(storage_error)?;
    confirm_loaded(config, &evaluation, &pending)
}

fn prepare_preview(
    config: &Config,
    evaluation: &Evaluation,
    request: QualityReviewRequest,
    created_at: String,
    created_unix_ms: u64,
    counter: u64,
) -> Result<PendingQualityReview, QualityReviewError> {
    validate_request(&request)?;
    if evaluation.id != request.evaluation_id {
        return Err(error(
            "not_found",
            "The requested Quality Review target was not found. Reload local history and preview again.",
        ));
    }
    let paths = review_paths(config)?;
    let binding = target_binding(evaluation, &request.target)?;
    let record_name = format!(
        "review-e{}-{}-{}-{}.md",
        evaluation.id,
        created_unix_ms,
        counter,
        safe_posting_title(&evaluation.posting)
    );
    if !controlled_record_name(&record_name) {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    let record_path = paths.directory.join(&record_name);
    if let Some(metadata) = existing_metadata(&record_path)? {
        if unsafe_link(&metadata) {
            return Err(error("invalid", DIRECTORY_MESSAGE));
        }
        return Err(error("conflict", WRITE_MESSAGE));
    }
    Ok(PendingQualityReview {
        config: config.clone(),
        request,
        binding,
        paths,
        record_name,
        created_at,
        created_unix_ms,
        counter,
    })
}

fn confirm_loaded(
    config: &Config,
    evaluation: &Evaluation,
    pending: &PendingQualityReview,
) -> Result<QualityReviewConfirmation, QualityReviewError> {
    if config != &pending.config || evaluation.id != pending.request.evaluation_id {
        return Err(error("conflict", CHANGED_MESSAGE));
    }
    if target_binding(evaluation, &pending.request.target)? != pending.binding {
        return Err(error("conflict", CHANGED_MESSAGE));
    }
    let current = review_paths(config)?;
    if current.repository != pending.paths.repository
        || current.docs != pending.paths.docs
        || current.directory != pending.paths.directory
        || current.index != pending.paths.index
    {
        return Err(error("conflict", CHANGED_MESSAGE));
    }
    let paths = ensure_review_directory(config)?;
    if paths.repository != pending.paths.repository
        || paths.directory != pending.paths.directory
        || paths.index != pending.paths.index
    {
        return Err(error("conflict", CHANGED_MESSAGE));
    }
    let record_path = paths.directory.join(&pending.record_name);
    let record = render_record(evaluation, pending)?;
    write_record_no_clobber(&paths, &record_path, record.as_bytes())?;
    let index_updated = update_index(&paths).is_ok();
    Ok(QualityReviewConfirmation {
        record_path: display_path(&record_path),
        index_path: display_path(&paths.index),
        index_updated,
    })
}

fn validate_request(request: &QualityReviewRequest) -> Result<(), QualityReviewError> {
    if !positive_id(&request.evaluation_id)
        || ![
            request.factuality,
            request.evidence_support,
            request.job_relevance,
            request.usability,
        ]
        .into_iter()
        .all(|score| (1..=5).contains(&score))
        || request.verdict.trim().is_empty()
        || request.verdict.len() > 4_096
        || request
            .notes
            .as_ref()
            .is_some_and(|notes| notes.len() > 65_536)
    {
        return Err(error("invalid", INVALID_MESSAGE));
    }
    if let QualityReviewTarget::GeneratedDocument { document_id } = &request.target {
        if !positive_id(document_id) {
            return Err(error("invalid", INVALID_MESSAGE));
        }
    }
    Ok(())
}

fn positive_id(value: &str) -> bool {
    value.parse::<u64>().ok().is_some_and(|number| number > 0)
}

enum ResolvedTarget<'a> {
    Evaluation {
        run: &'a Run,
        report: &'a serde_json::Value,
    },
    GeneratedDocument {
        run: &'a Run,
        document: &'a GeneratedDocument,
    },
}

fn resolve_target<'a>(
    evaluation: &'a Evaluation,
    target: &QualityReviewTarget,
) -> Result<ResolvedTarget<'a>, QualityReviewError> {
    match target {
        QualityReviewTarget::Evaluation => {
            if evaluation.lifecycle != "accepted" {
                return Err(error("conflict", PROVENANCE_MESSAGE));
            }
            let run_id = evaluation
                .accepted_run_id
                .as_deref()
                .ok_or_else(|| error("conflict", PROVENANCE_MESSAGE))?;
            let report = evaluation
                .accepted_report
                .as_ref()
                .ok_or_else(|| error("conflict", PROVENANCE_MESSAGE))?;
            let run = evaluation
                .runs
                .iter()
                .find(|run| run.id == run_id && run.purpose == "evaluation")
                .ok_or_else(|| error("conflict", PROVENANCE_MESSAGE))?;
            Ok(ResolvedTarget::Evaluation { run, report })
        }
        QualityReviewTarget::GeneratedDocument { document_id } => {
            let document = evaluation
                .documents
                .iter()
                .find(|document| document.id == *document_id)
                .ok_or_else(|| {
                    error(
                        "not_found",
                        "The requested Quality Review target was not found. Reload local history and preview again.",
                    )
                })?;
            let run_id = document
                .generation_run_id
                .as_deref()
                .ok_or_else(|| error("conflict", PROVENANCE_MESSAGE))?;
            let run = evaluation
                .runs
                .iter()
                .find(|run| run.id == run_id && run.purpose == "document_generation")
                .ok_or_else(|| error("conflict", PROVENANCE_MESSAGE))?;
            Ok(ResolvedTarget::GeneratedDocument { run, document })
        }
    }
}

fn target_binding(
    evaluation: &Evaluation,
    target: &QualityReviewTarget,
) -> Result<TargetBinding, QualityReviewError> {
    match resolve_target(evaluation, target)? {
        ResolvedTarget::Evaluation { run, report } => Ok(TargetBinding::Evaluation {
            accepted_run_id: run.id.clone(),
            accepted_report: report.clone(),
        }),
        ResolvedTarget::GeneratedDocument { run, document } => {
            Ok(TargetBinding::GeneratedDocument {
                document_id: document.id.clone(),
                kind: document.kind.clone(),
                generated_content: document.generated_content.clone(),
                content: document.content.clone(),
                updated_at: document.updated_at.clone(),
                generation_run_id: run.id.clone(),
            })
        }
    }
}

fn review_paths(config: &Config) -> Result<ReviewPaths, QualityReviewError> {
    let repository = checked_repository(&config.repository)?;
    let docs = repository.join("docs");
    let docs_exists = checked_existing_directory(&docs, &repository)?;
    let directory = docs.join("quality-reviews");
    let directory_exists = if docs_exists {
        checked_existing_directory(&directory, &repository)?
    } else {
        false
    };
    if directory_exists {
        check_review_directory_contents(&directory)?;
    }
    Ok(ReviewPaths {
        repository,
        docs,
        index: directory.join("index.md"),
        directory,
    })
}

fn checked_repository(value: &str) -> Result<PathBuf, QualityReviewError> {
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(error("invalid", DIRECTORY_MESSAGE));
    }
    check_existing_components(path)?;
    let metadata = existing_metadata(path)?.ok_or_else(|| error("missing", DIRECTORY_MESSAGE))?;
    if unsafe_link(&metadata) || !metadata.is_dir() {
        return Err(error("invalid", DIRECTORY_MESSAGE));
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| error("unavailable", DIRECTORY_MESSAGE))?;
    let metadata =
        existing_metadata(&canonical)?.ok_or_else(|| error("missing", DIRECTORY_MESSAGE))?;
    if unsafe_link(&metadata) || !metadata.is_dir() {
        return Err(error("invalid", DIRECTORY_MESSAGE));
    }
    Ok(canonical)
}

fn check_existing_components(path: &Path) -> Result<(), QualityReviewError> {
    let normal_count = path
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .count();
    let mut normal_seen = 0;
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => current.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => return Err(error("invalid", DIRECTORY_MESSAGE)),
            Component::Normal(_) => {
                current.push(component.as_os_str());
                normal_seen += 1;
                let metadata = existing_metadata(&current)?
                    .ok_or_else(|| error("missing", DIRECTORY_MESSAGE))?;
                if unsafe_link(&metadata) || (normal_seen < normal_count && !metadata.is_dir()) {
                    return Err(error("invalid", DIRECTORY_MESSAGE));
                }
            }
        }
    }
    Ok(())
}

fn checked_existing_directory(path: &Path, repository: &Path) -> Result<bool, QualityReviewError> {
    let Some(metadata) = existing_metadata(path)? else {
        return Ok(false);
    };
    if unsafe_link(&metadata) || !metadata.is_dir() {
        return Err(error("invalid", DIRECTORY_MESSAGE));
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| error("unavailable", DIRECTORY_MESSAGE))?;
    if !path_within(&canonical, repository) {
        return Err(error("invalid", DIRECTORY_MESSAGE));
    }
    Ok(true)
}

fn existing_metadata(path: &Path) -> Result<Option<fs::Metadata>, QualityReviewError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(value) if value.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(error("unavailable", DIRECTORY_MESSAGE)),
    }
}

#[cfg(windows)]
fn unsafe_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes()
        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
}

#[cfg(not(windows))]
fn unsafe_link(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn check_review_directory_contents(directory: &Path) -> Result<(), QualityReviewError> {
    for entry in fs::read_dir(directory).map_err(|_| error("unavailable", DIRECTORY_MESSAGE))? {
        let entry = entry.map_err(|_| error("unavailable", DIRECTORY_MESSAGE))?;
        let metadata = existing_metadata(&entry.path())?
            .ok_or_else(|| error("unavailable", DIRECTORY_MESSAGE))?;
        if unsafe_link(&metadata) || !metadata.is_file() {
            return Err(error("invalid", DIRECTORY_MESSAGE));
        }
    }
    Ok(())
}

fn ensure_review_directory(config: &Config) -> Result<ReviewPaths, QualityReviewError> {
    let paths = review_paths(config)?;
    create_directory_if_missing(&paths.docs, &paths.repository)?;
    create_directory_if_missing(&paths.directory, &paths.repository)?;
    review_paths(config)
}

fn create_directory_if_missing(path: &Path, repository: &Path) -> Result<(), QualityReviewError> {
    if checked_existing_directory(path, repository)? {
        return Ok(());
    }
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(value) if value.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(error("unavailable", WRITE_MESSAGE)),
    }
    if !checked_existing_directory(path, repository)? {
        return Err(error("unavailable", WRITE_MESSAGE));
    }
    Ok(())
}

fn write_record_no_clobber(
    paths: &ReviewPaths,
    record_path: &Path,
    content: &[u8],
) -> Result<(), QualityReviewError> {
    let checked = review_paths_from_paths(paths)?;
    if checked.directory != paths.directory {
        return Err(error("conflict", CHANGED_MESSAGE));
    }
    if let Some(metadata) = existing_metadata(record_path)? {
        if unsafe_link(&metadata) {
            return Err(error("invalid", DIRECTORY_MESSAGE));
        }
        return Err(error("conflict", WRITE_MESSAGE));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(&paths.directory)
        .map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    temporary
        .write_all(content)
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    temporary
        .persist_noclobber(record_path)
        .map_err(|_| error("conflict", WRITE_MESSAGE))?;
    Ok(())
}

fn review_paths_from_paths(paths: &ReviewPaths) -> Result<ReviewPaths, QualityReviewError> {
    let config = Config {
        repository: display_path(&paths.repository),
        working_directory: String::new(),
        opencode_executable: String::new(),
        career_material_paths: Vec::new(),
        db_host: String::new(),
        db_port: 0,
        db_name: String::new(),
        db_user: String::new(),
        password_env: String::new(),
    };
    review_paths(&config)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct IndexMarker {
    schema: String,
    review_id: String,
    evaluation_id: String,
    review_type: String,
    record_file: String,
    created_at: String,
    created_unix_ms: u64,
    counter: u64,
}

fn update_index(paths: &ReviewPaths) -> Result<(), QualityReviewError> {
    let markers = collect_markers(&paths.directory)?;
    let existing = match existing_metadata(&paths.index)? {
        Some(metadata) if !unsafe_link(&metadata) && metadata.is_file() => {
            fs::read(&paths.index).map_err(|_| error("unavailable", WRITE_MESSAGE))?
        }
        Some(_) => return Err(error("invalid", DIRECTORY_MESSAGE)),
        None => Vec::new(),
    };
    let existing = String::from_utf8(existing).map_err(|_| error("invalid", WRITE_MESSAGE))?;
    let content = merge_index_block(&existing, &render_index_block(&markers));
    let mut temporary = tempfile::NamedTempFile::new_in(&paths.directory)
        .map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    temporary
        .write_all(content.as_bytes())
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    temporary
        .persist(&paths.index)
        .map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    Ok(())
}

fn collect_markers(directory: &Path) -> Result<Vec<IndexMarker>, QualityReviewError> {
    let mut markers = Vec::new();
    for entry in fs::read_dir(directory).map_err(|_| error("unavailable", WRITE_MESSAGE))? {
        let entry = entry.map_err(|_| error("unavailable", WRITE_MESSAGE))?;
        let path = entry.path();
        let metadata =
            existing_metadata(&path)?.ok_or_else(|| error("unavailable", WRITE_MESSAGE))?;
        if unsafe_link(&metadata) || !metadata.is_file() {
            return Err(error("invalid", DIRECTORY_MESSAGE));
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == "index.md" || !name.ends_with(".md") {
            continue;
        }
        if let Some(marker) = read_marker(&path) {
            if valid_marker(&marker, &name) {
                markers.push(marker);
            }
        }
    }
    Ok(markers)
}

fn read_marker(path: &Path) -> Option<IndexMarker> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(8_192)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let value = text.lines().find_map(|line| {
        line.strip_prefix(RECORD_MARKER_START)
            .and_then(|line| line.strip_suffix(RECORD_MARKER_END))
    })?;
    serde_json::from_str(value).ok()
}

fn valid_marker(marker: &IndexMarker, name: &str) -> bool {
    marker.schema == RECORD_SCHEMA
        && marker.record_file == name
        && marker.review_id == name.trim_end_matches(".md")
        && controlled_record_name(name)
        && positive_id(&marker.evaluation_id)
        && matches!(
            marker.review_type.as_str(),
            "evaluation" | "generated_document"
        )
        && marker
            .created_at
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b':' | b'.' | b'T' | b'Z'))
}

fn render_index_block(markers: &[IndexMarker]) -> String {
    let mut grouped = BTreeMap::<u64, Vec<&IndexMarker>>::new();
    for marker in markers {
        if let Ok(evaluation_id) = marker.evaluation_id.parse::<u64>() {
            grouped.entry(evaluation_id).or_default().push(marker);
        }
    }
    let mut output = String::from(INDEX_BLOCK_START);
    output.push_str("\n\n## Generated Quality Review index\n");
    for (evaluation_id, entries) in grouped.iter_mut() {
        entries.sort_by_key(|entry| {
            (
                entry.created_unix_ms,
                entry.counter,
                entry.record_file.as_str(),
            )
        });
        let latest = entries.last().unwrap();
        output.push_str(&format!("\n### Evaluation {evaluation_id}\n\n"));
        output.push_str(&format!(
            "- Latest: [{}]({})\n- Full history:\n",
            latest.review_id, latest.record_file
        ));
        for entry in entries {
            output.push_str(&format!(
                "  - [{}]({}) — {}\n",
                entry.review_id, entry.record_file, entry.review_type
            ));
        }
    }
    output.push_str("\n");
    output.push_str(INDEX_BLOCK_END);
    output.push('\n');
    output
}

fn merge_index_block(existing: &str, block: &str) -> String {
    if let Some(start) = existing.find(INDEX_BLOCK_START) {
        if let Some(end) = existing[start..].find(INDEX_BLOCK_END) {
            let end = start + end + INDEX_BLOCK_END.len();
            return format!("{}{}{}", &existing[..start], block, &existing[end..]);
        }
    }
    if existing.is_empty() {
        block.to_owned()
    } else {
        format!("{existing}\n\n{block}")
    }
}

fn render_record(
    evaluation: &Evaluation,
    pending: &PendingQualityReview,
) -> Result<String, QualityReviewError> {
    let target = resolve_target(evaluation, &pending.request.target)?;
    let review_type = match &target {
        ResolvedTarget::Evaluation { .. } => "evaluation",
        ResolvedTarget::GeneratedDocument { .. } => "generated_document",
    };
    let review_id = pending.record_name.trim_end_matches(".md");
    let marker = IndexMarker {
        schema: RECORD_SCHEMA.into(),
        review_id: review_id.into(),
        evaluation_id: evaluation.id.clone(),
        review_type: review_type.into(),
        record_file: pending.record_name.clone(),
        created_at: pending.created_at.clone(),
        created_unix_ms: pending.created_unix_ms,
        counter: pending.counter,
    };
    let marker = serde_json::to_string(&marker).map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    let run = match &target {
        ResolvedTarget::Evaluation { run, .. } | ResolvedTarget::GeneratedDocument { run, .. } => {
            *run
        }
    };
    let mut output = String::from("# Quality Review\n\n");
    output.push_str(RECORD_MARKER_START);
    output.push_str(&marker);
    output.push_str(RECORD_MARKER_END);
    output.push_str("\n\n## Review metadata\n\n");
    output.push_str("- Schema: `jobfinder.quality-review.v1`\n");
    output.push_str(&format!("- Review ID: `{review_id}`\n"));
    output.push_str(&format!("- Review type: `{review_type}`\n"));
    output.push_str(&format!("- Timestamp: `{}`\n", pending.created_at));
    output.push_str(&format!("- Evaluation ID: `{}`\n", evaluation.id));
    output.push_str(&format!("- Index record file: `{}`\n", pending.record_name));
    if let ResolvedTarget::GeneratedDocument { document, .. } = &target {
        output.push_str(&format!("- Generated Document ID: `{}`\n", document.id));
        append_block(
            &mut output,
            "Generated Document kind",
            "text",
            &document.kind,
        );
    }

    output.push_str("\n## Posting\n\n");
    append_block(&mut output, "Exact posting", "text", &evaluation.posting);

    output.push_str("\n## Frozen source snapshots\n");
    if evaluation.snapshots.is_empty() {
        output.push_str("\nUnavailable: this Evaluation retained no frozen source snapshots.\n");
    }
    for snapshot in &evaluation.snapshots {
        output.push_str(&format!("\n### Snapshot {}\n\n", snapshot.position + 1));
        output.push_str(&format!(
            "- Stored byte length: `{}`\n",
            snapshot.byte_length
        ));
        match snapshot.modified_unix_ms {
            Some(modified) => output.push_str(&format!(
                "- Source modified Unix milliseconds: `{modified}`\n"
            )),
            None => output
                .push_str("- Source modified Unix milliseconds: unavailable (not retained).\n"),
        }
        append_block(&mut output, "Source path", "text", &snapshot.source_path);
        append_bytes_block(&mut output, "Exact snapshot content", &snapshot.content);
    }

    output.push_str("\n## Reviewed output\n");
    match &target {
        ResolvedTarget::Evaluation { report, .. } => {
            output.push_str("\nThe retained accepted-report JSON value is the exact reviewed data. Original wire JSON formatting is unavailable because PostgreSQL JSONB stores the parsed value.\n");
            let report = serde_json::to_string_pretty(report)
                .map_err(|_| error("unavailable", WRITE_MESSAGE))?;
            append_block(&mut output, "Retained accepted report", "json", &report);
        }
        ResolvedTarget::GeneratedDocument { document, .. } => {
            append_block(
                &mut output,
                "Original generated document content",
                "markdown",
                &document.generated_content,
            );
            append_block(
                &mut output,
                "Current saved document content",
                "markdown",
                &document.content,
            );
            append_block(
                &mut output,
                "Generated Document updated at",
                "text",
                &document.updated_at,
            );
        }
    }

    output.push_str("\n## Run provenance\n\n");
    output.push_str(&format!("- Run ID: `{}`\n", run.id));
    output.push_str(&format!("- Run purpose: `{}`\n", run.purpose));
    output.push_str(&format!(
        "- Generation strategy: `{}` (retained Run purpose)\n",
        run.purpose
    ));
    append_block(&mut output, "Prompt version", "text", &run.prompt_version);
    append_block(
        &mut output,
        "Contract version",
        "text",
        &run.contract_version,
    );
    append_block(&mut output, "Model", "text", &run.model);
    append_block(&mut output, "Effort", "text", &run.effort);
    append_block(&mut output, "Lifecycle", "text", &run.lifecycle);
    append_block(&mut output, "Created at", "text", &run.created_at);
    append_optional_block(&mut output, "Started at", run.started_at.as_deref());
    append_optional_block(&mut output, "Finished at", run.finished_at.as_deref());
    match run.duration_ms {
        Some(duration) => output.push_str(&format!("\n- Measured duration: `{duration}` ms\n")),
        None => output.push_str("\n- Measured duration: unavailable (not retained).\n"),
    }
    match &run.stage_timings {
        Some(timings) => {
            output.push_str(&format!(
                "- Prompt build: `{}` ms\n",
                timings.prompt_build_ms
            ));
            output.push_str(&format!("- Model run: `{}` ms\n", timings.model_run_ms));
            output.push_str(&format!(
                "- Normalization: `{}` ms\n",
                timings.normalization_ms
            ));
            output.push_str(&format!("- Persistence: `{}` ms\n", timings.persistence_ms));
        }
        None => {
            output.push_str("- Stage timings: unavailable (per-stage timings were not retained).\n")
        }
    }

    output.push_str("\n## Exact prompt\n");
    append_block(&mut output, "Prompt", "text", &run.prompt);

    output.push_str("\n## Raw diagnostics\n");
    append_stream_block(&mut output, "Raw stdout bytes", run, "stdout");
    append_stream_block(&mut output, "Raw stderr bytes", run, "stderr");
    for diagnostic in run
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.kind != "stdout" && diagnostic.kind != "stderr")
    {
        append_block(
            &mut output,
            "Other diagnostic kind",
            "text",
            &diagnostic.kind,
        );
        append_bytes_block(&mut output, "Other diagnostic bytes", &diagnostic.content);
    }

    output.push_str("\n## Retained sizes\n\n");
    output.push_str(&format!(
        "- Posting bytes: `{}`\n",
        evaluation.posting.len()
    ));
    output.push_str(&format!(
        "- Frozen snapshot bytes: `{}`\n",
        evaluation
            .snapshots
            .iter()
            .map(|snapshot| snapshot.content.len())
            .sum::<usize>()
    ));
    output.push_str(&format!("- Prompt bytes: `{}`\n", run.prompt.len()));
    output.push_str(&format!(
        "- Retained stdout bytes: `{}`\n",
        stream_bytes(run, "stdout").len()
    ));
    output.push_str(&format!(
        "- Retained stderr bytes: `{}`\n",
        stream_bytes(run, "stderr").len()
    ));
    match resolve_target(evaluation, &pending.request.target)? {
        ResolvedTarget::Evaluation { report, .. } => output.push_str(&format!(
            "- Retained accepted-report JSON bytes: `{}`\n",
            serde_json::to_vec(report)
                .map_err(|_| error("unavailable", WRITE_MESSAGE))?
                .len()
        )),
        ResolvedTarget::GeneratedDocument { document, .. } => {
            output.push_str(&format!(
                "- Original generated document bytes: `{}`\n",
                document.generated_content.len()
            ));
            output.push_str(&format!(
                "- Current saved document bytes: `{}`\n",
                document.content.len()
            ));
        }
    }

    output.push_str("\n## Human assessment\n\n");
    output.push_str(&format!(
        "- Factuality: `{}/5`\n",
        pending.request.factuality
    ));
    output.push_str(&format!(
        "- Evidence support: `{}/5`\n",
        pending.request.evidence_support
    ));
    output.push_str(&format!(
        "- Job relevance: `{}/5`\n",
        pending.request.job_relevance
    ));
    output.push_str(&format!("- Usability: `{}/5`\n", pending.request.usability));
    append_block(&mut output, "Verdict", "text", &pending.request.verdict);
    match &pending.request.notes {
        Some(notes) => append_block(&mut output, "Reviewer notes", "text", notes),
        None => output.push_str("\n### Reviewer notes\n\nNo notes supplied.\n"),
    }
    Ok(output)
}

fn append_optional_block(output: &mut String, heading: &str, value: Option<&str>) {
    match value {
        Some(value) => append_block(output, heading, "text", value),
        None => output.push_str(&format!("\n### {heading}\n\nUnavailable: not retained.\n")),
    }
}

fn append_stream_block(output: &mut String, heading: &str, run: &Run, stream: &str) {
    let bytes = stream_bytes(run, stream);
    if bytes.is_empty()
        && !run
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.kind == stream)
    {
        output.push_str(&format!(
            "\n### {heading}\n\nUnavailable: no {stream} bytes were retained for this Run.\n"
        ));
    } else {
        append_bytes_block(output, heading, &bytes);
    }
}

fn stream_bytes(run: &Run, stream: &str) -> Vec<u8> {
    run.diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.kind == stream)
        .flat_map(|diagnostic| diagnostic.content.iter().copied())
        .collect()
}

fn append_block(output: &mut String, heading: &str, language: &str, content: &str) {
    output.push_str(&format!("\n### {heading}\n\n"));
    append_fence(output, language, content);
}

fn append_bytes_block(output: &mut String, heading: &str, bytes: &[u8]) {
    match std::str::from_utf8(bytes) {
        Ok(text) => append_block(output, heading, "utf8", text),
        Err(_) => append_block(output, heading, "hex", &hex(bytes)),
    }
}

fn append_fence(output: &mut String, language: &str, content: &str) {
    let fence = "~".repeat(longest_tilde_run(content).max(3) + 1);
    output.push_str(&fence);
    output.push_str(language);
    output.push('\n');
    output.push_str(content);
    if !content.ends_with('\n') {
        output.push('\n');
    }
    output.push_str(&fence);
    output.push('\n');
}

fn longest_tilde_run(content: &str) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for byte in content.bytes() {
        if byte == b'~' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut value = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        value.push(DIGITS[(byte >> 4) as usize] as char);
        value.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    value
}

fn safe_posting_title(posting: &str) -> String {
    let mut title = String::new();
    for byte in posting.lines().next().unwrap_or_default().bytes() {
        if title.len() == 48 {
            break;
        }
        if byte.is_ascii_alphanumeric() {
            title.push((byte as char).to_ascii_lowercase());
        } else if !title.is_empty() && !title.ends_with("-") {
            title.push('-');
        }
    }
    let title = title.trim_matches('-');
    if title.is_empty() {
        "posting".into()
    } else {
        title.into()
    }
}

fn controlled_record_name(value: &str) -> bool {
    value.len() <= 160
        && value.starts_with("review-e")
        && value.ends_with(".md")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
}

fn review_timestamp() -> Result<(String, u64), QualityReviewError> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| error("unavailable", WRITE_MESSAGE))?
        .as_millis();
    let millis = u64::try_from(millis).map_err(|_| error("unavailable", WRITE_MESSAGE))?;
    Ok((utc_timestamp(millis), millis))
}

fn utc_timestamp(millis: u64) -> String {
    let seconds = i64::try_from(millis / 1_000).unwrap_or(i64::MAX);
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60,
        millis % 1_000
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        setup::default_opencode_executable,
        storage::{GeneratedDocument, RunDiagnostic, Snapshot},
    };
    use serde_json::json;

    fn fixture(root: &Path) -> (Config, Evaluation) {
        let repository = root.join("repository");
        let working = root.join("working");
        fs::create_dir(&repository).unwrap();
        fs::create_dir(&working).unwrap();
        let config = Config {
            repository: display_path(&repository),
            working_directory: display_path(&working),
            opencode_executable: default_opencode_executable(),
            career_material_paths: Vec::new(),
            db_host: "127.0.0.1".into(),
            db_port: 5432,
            db_name: "disposable".into(),
            db_user: "test_user".into(),
            password_env: String::new(),
        };
        let evaluation = Evaluation {
            id: "7".into(),
            posting: "Senior Engineer / ~~~\nRole details".into(),
            lifecycle: "accepted".into(),
            accepted_report: Some(json!({"score": 91, "recommendation": "Strong match"})),
            accepted_run_id: Some("11".into()),
            created_at: "2026-09-11T12:00:00Z".into(),
            snapshots: vec![Snapshot {
                position: 0,
                source_path: "C:\\career\\cv.md".into(),
                content: b"frozen ~~ CV".to_vec(),
                byte_length: 12,
                modified_unix_ms: Some(1),
            }],
            runs: vec![
                Run {
                    id: "11".into(),
                    prior_run_id: None,
                    purpose: "evaluation".into(),
                    prompt: "Exact prompt with ~~~~".into(),
                    prompt_version: "evaluation.v1".into(),
                    contract_version: "jobfinder.run.v1".into(),
                    model: "test-model".into(),
                    effort: "medium".into(),
                    lifecycle: "completed".into(),
                    created_at: "2026-09-11T12:00:00Z".into(),
                    started_at: Some("2026-09-11T12:00:01Z".into()),
                    finished_at: Some("2026-09-11T12:00:03Z".into()),
                    duration_ms: Some(2_000),
                    stage_timings: Some(crate::storage::RunStageTimings {
                        prompt_build_ms: 10,
                        model_run_ms: 1_900,
                        normalization_ms: 20,
                        persistence_ms: 70,
                    }),
                    diagnostics: vec![
                        RunDiagnostic {
                            position: 0,
                            kind: "stdout".into(),
                            content: b"raw stdout".to_vec(),
                            recorded_at: "2026-09-11T12:00:03Z".into(),
                        },
                        RunDiagnostic {
                            position: 1,
                            kind: "stderr".into(),
                            content: vec![0, 255],
                            recorded_at: "2026-09-11T12:00:03Z".into(),
                        },
                    ],
                },
                Run {
                    id: "12".into(),
                    prior_run_id: None,
                    purpose: "document_generation".into(),
                    prompt: "Document prompt".into(),
                    prompt_version: "documents.v1".into(),
                    contract_version: "jobfinder.run.v1".into(),
                    model: "test-model".into(),
                    effort: "medium".into(),
                    lifecycle: "completed".into(),
                    created_at: "2026-09-11T12:01:00Z".into(),
                    started_at: Some("2026-09-11T12:01:01Z".into()),
                    finished_at: Some("2026-09-11T12:01:03Z".into()),
                    duration_ms: Some(2_000),
                    stage_timings: None,
                    diagnostics: Vec::new(),
                },
            ],
            documents: vec![GeneratedDocument {
                id: "21".into(),
                kind: "cv".into(),
                generated_content: "# Original CV".into(),
                content: "# Current CV".into(),
                updated_at: "2026-09-11T12:02:00Z".into(),
                generation_run_id: Some("12".into()),
            }],
        };
        (config, evaluation)
    }

    fn request(target: QualityReviewTarget) -> QualityReviewRequest {
        QualityReviewRequest {
            evaluation_id: "7".into(),
            target,
            factuality: 5,
            evidence_support: 4,
            job_relevance: 5,
            usability: 4,
            verdict: "Ready ~~ with notes".into(),
            notes: Some("Reviewed manually.".into()),
        }
    }

    #[test]
    fn preview_does_not_mutate_a_configured_non_git_repository() {
        let temp = tempfile::tempdir().unwrap();
        let (config, evaluation) = fixture(temp.path());
        let previews = PendingQualityReviews::default();
        let preview = previews
            .preview_for(
                &config,
                &evaluation,
                request(QualityReviewTarget::Evaluation),
            )
            .unwrap();

        assert!(preview.record_path.contains("docs"));
        assert!(
            preview
                .index_path
                .ends_with("docs\\quality-reviews\\index.md")
                || preview
                    .index_path
                    .ends_with("docs/quality-reviews/index.md")
        );
        assert!(!Path::new(&config.repository).join("docs").exists());
        assert!(!Path::new(&config.working_directory).join("docs").exists());
    }

    #[test]
    fn confirmation_creates_a_record_and_index_with_material_provenance_and_assessment() {
        let temp = tempfile::tempdir().unwrap();
        let (config, evaluation) = fixture(temp.path());
        let previews = PendingQualityReviews::default();
        let preview = previews
            .preview_for(
                &config,
                &evaluation,
                request(QualityReviewTarget::Evaluation),
            )
            .unwrap();
        let confirmation = confirm_loaded(
            &config,
            &evaluation,
            &previews.take(&preview.preview_id).unwrap(),
        )
        .unwrap();

        let record = fs::read_to_string(&confirmation.record_path).unwrap();
        assert!(Path::new(&confirmation.index_path).is_file());
        for expected in [
            "jobfinder.quality-review.v1",
            "Senior Engineer / ~~~",
            "frozen ~~ CV",
            "Exact prompt with ~~~~",
            "raw stdout",
            "00ff",
            "evaluation.v1",
            "Measured duration: `2000` ms",
            "Prompt build: `10` ms",
            "Model run: `1900` ms",
            "Normalization: `20` ms",
            "Persistence: `70` ms",
            "Factuality: `5/5`",
            "Ready ~~ with notes",
        ] {
            assert!(record.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn two_confirmed_reviews_keep_individual_history_and_manual_index_content() {
        let temp = tempfile::tempdir().unwrap();
        let (config, evaluation) = fixture(temp.path());
        let reviews = Path::new(&config.repository)
            .join("docs")
            .join("quality-reviews");
        fs::create_dir_all(&reviews).unwrap();
        fs::write(reviews.join("index.md"), "# Manual introduction\n").unwrap();
        let previews = PendingQualityReviews::default();
        let first = previews
            .preview_for(
                &config,
                &evaluation,
                request(QualityReviewTarget::Evaluation),
            )
            .unwrap();
        let first_confirmation = confirm_loaded(
            &config,
            &evaluation,
            &previews.take(&first.preview_id).unwrap(),
        )
        .unwrap();
        let second = previews
            .preview_for(
                &config,
                &evaluation,
                request(QualityReviewTarget::GeneratedDocument {
                    document_id: "21".into(),
                }),
            )
            .unwrap();
        let second_confirmation = confirm_loaded(
            &config,
            &evaluation,
            &previews.take(&second.preview_id).unwrap(),
        )
        .unwrap();

        assert_ne!(
            first_confirmation.record_path,
            second_confirmation.record_path
        );
        assert!(Path::new(&first_confirmation.record_path).is_file());
        assert!(Path::new(&second_confirmation.record_path).is_file());
        let document_record = fs::read_to_string(&second_confirmation.record_path).unwrap();
        for expected in [
            "Generated Document ID: `21`",
            "Original generated document content",
            "# Original CV",
            "Document prompt",
            "document_generation",
        ] {
            assert!(document_record.contains(expected), "missing {expected}");
        }
        assert!(document_record
            .contains("Stage timings: unavailable (per-stage timings were not retained)."));
        let index = fs::read_to_string(second_confirmation.index_path).unwrap();
        assert!(index.contains("# Manual introduction"));
        assert!(index.contains(
            Path::new(&first_confirmation.record_path)
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        ));
        assert!(index.contains(
            Path::new(&second_confirmation.record_path)
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        ));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn preview_rejects_a_descendant_link_escape() {
        let temp = tempfile::tempdir().unwrap();
        let (config, evaluation) = fixture(temp.path());
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let link = Path::new(&config.repository).join("docs");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        #[cfg(windows)]
        crate::setup::tests::junction(&link, &outside);

        let error = PendingQualityReviews::default()
            .preview_for(
                &config,
                &evaluation,
                request(QualityReviewTarget::Evaluation),
            )
            .unwrap_err();
        assert_eq!(error.code, "invalid");
        assert!(!serde_json::to_string(&error).unwrap().contains("outside"));
    }
}
