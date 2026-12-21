//! Per-user learning, independent of PostgreSQL and the document's Save action.
use super::{Preference, PENDING, RULES};
use crate::{development, setup, Config, Store};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

const HISTORY: &str = "document-reviews.json";
const UNAVAILABLE: &str =
    "Learning History could not be read or saved. Check the app configuration folder.";
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const INVALID_ROOT: &str = "Select a separate, local jobFinder source checkout outside your career materials and app folders.";

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    pub checkout: String,
    pub preferences: Vec<Preference>,
    pub(super) reviews: Vec<Review>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Review {
    pub id: String,
    pub created_at: String,
    pub document_id: Option<String>,
    pub summary: String,
    pub feedback: Vec<String>,
    pub suggestions: Vec<String>,
    pub defects: Vec<String>,
    pub learned: Vec<String>,
    pub status: String,
}

pub(super) fn checkout_path(
    store: &Store,
    config: &Config,
    checkout: &str,
) -> Result<PathBuf, String> {
    let path = setup::directory(checkout).map_err(|_| INVALID_ROOT)?;
    if [&config.repository, &config.working_directory]
        .into_iter()
        .chain(config.all_career_material_paths())
        .chain(&config.prepared_paragraphs_path)
        .map(Path::new)
        .chain([store.directory.as_path(), store.webview_directory.as_path()])
        .any(|p| setup::path_within(&path, p) || setup::path_within(p, &path))
    {
        return Err(INVALID_ROOT.into());
    }
    let root = PathBuf::from(setup::display_path(&path));
    development::validate(&root)?;
    Ok(root)
}

fn lock_file(directory: &Path, name: &str) -> Result<File, String> {
    let path = directory.join(name);
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(UNAVAILABLE.into());
    }
    File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .read(true)
        .open(path)
        .map_err(|_| UNAVAILABLE.into())
}

// Holding the handle until completion allows another process to distinguish
// a running rebuild from one interrupted by an application exit.
pub(super) fn try_build(directory: &Path) -> Result<Option<File>, String> {
    let lock = lock_file(directory, "feedback-build.lock")?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(_) => Err(UNAVAILABLE.into()),
    }
}

pub(super) fn read(directory: &Path) -> Result<History, String> {
    let path = directory.join(HISTORY);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(History::default()),
        Ok(m) if m.is_file() && m.len() <= MAX_BYTES => {}
        _ => return Err(UNAVAILABLE.into()),
    }
    let mut history: History = serde_json::from_slice(&fs::read(path).map_err(|_| UNAVAILABLE)?)
        .map_err(|_| UNAVAILABLE)?;
    if history
        .preferences
        .iter()
        .any(|p| !RULES.contains(&p.rule.as_str()) || !valid_scope(&p.language))
    {
        return Err(UNAVAILABLE.into());
    }
    if history.reviews.iter().any(|r| r.status == PENDING) && try_build(directory)?.is_some() {
        for review in history.reviews.iter_mut().filter(|r| r.status == PENDING) {
            review.status = "Build interrupted. Inspect the checkout before retrying.".into();
        }
    }
    Ok(history)
}

pub(super) fn update(
    directory: &Path,
    change: impl FnOnce(&mut History) -> Result<(), String>,
) -> Result<History, String> {
    let lock = lock_file(directory, "document-reviews.lock")?;
    lock.lock().map_err(|_| UNAVAILABLE)?;
    let mut history = read(directory)?;
    change(&mut history)?;
    let file = tempfile::NamedTempFile::new_in(directory).map_err(|_| UNAVAILABLE)?;
    serde_json::to_writer(file.as_file(), &history).map_err(|_| UNAVAILABLE)?;
    if file.as_file().metadata().map_err(|_| UNAVAILABLE)?.len() > MAX_BYTES {
        return Err(
            "Learning History is full. Archive document-reviews.json before continuing.".into(),
        );
    }
    file.as_file().sync_all().map_err(|_| UNAVAILABLE)?;
    file.persist(directory.join(HISTORY))
        .map_err(|_| UNAVAILABLE)?;
    Ok(history)
}

pub(super) fn valid_scope(language: &str) -> bool {
    matches!(language, "english" | "german" | "both")
}

impl History {
    pub(super) fn learn(&mut self, preference: Preference) {
        // A shared choice replaces both language-specific ones. A repeat
        // in one language must not turn off the other language.
        if self
            .preferences
            .iter()
            .any(|p| p.rule == preference.rule && p.language == "both")
        {
            return;
        }
        self.preferences.retain(|p| {
            p.rule != preference.rule
                || (preference.language != "both" && preference.language != p.language)
        });
        self.preferences.push(preference);
    }
}
