use crate::setup::{display_path, path_within, same_path, source_file, Config};
use serde::Serialize;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_BATCH_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_PREPARED_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum PreparedInput<T> {
    NotConfigured,
    Unavailable,
    Captured(T),
}

// Historical BYTEA encoding. Keep it at the snapshot boundary.
const UNAVAILABLE_PREPARED_SNAPSHOT: &[u8] = &[0xff];

impl PreparedInput<Vec<u8>> {
    pub(crate) fn as_bytes(&self) -> PreparedInput<&[u8]> {
        match self {
            Self::NotConfigured => PreparedInput::NotConfigured,
            Self::Unavailable => PreparedInput::Unavailable,
            Self::Captured(bytes) => PreparedInput::Captured(bytes),
        }
    }

    pub(crate) fn into_snapshot(self) -> Option<Vec<u8>> {
        match self {
            Self::NotConfigured => None,
            Self::Unavailable => Some(UNAVAILABLE_PREPARED_SNAPSHOT.to_owned()),
            Self::Captured(bytes) => Some(bytes),
        }
    }
}

impl<'a> PreparedInput<&'a [u8]> {
    pub(crate) fn from_snapshot(bytes: Option<&'a [u8]>) -> Self {
        match bytes {
            None => Self::NotConfigured,
            Some(UNAVAILABLE_PREPARED_SNAPSHOT) => Self::Unavailable,
            Some(bytes) => Self::Captured(bytes),
        }
    }
}

pub(crate) fn prepared_paragraphs(config: &Config) -> PreparedInput<Vec<u8>> {
    let Some(value) = config.prepared_paragraphs_path.as_deref() else {
        return PreparedInput::NotConfigured;
    };
    let capture = || {
        let path = source_file(value).ok()?;
        if !same_path(Path::new(value), &path) || !path_within(&path, Path::new(&config.repository))
        {
            return None;
        }
        let file = File::open(&path).ok()?;
        if !same_path(&opened_path(&file, &path).ok()?, &path) || !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut content = Vec::new();
        file.take(MAX_PREPARED_BYTES as u64 + 1)
            .read_to_end(&mut content)
            .ok()?;
        (content.len() <= MAX_PREPARED_BYTES).then_some(content)
    };
    capture().map_or(PreparedInput::Unavailable, PreparedInput::Captured)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSnapshot {
    pub source_path: String,
    pub content: Vec<u8>,
    pub byte_length: u64,
    pub modified_unix_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct SourceError {
    pub code: &'static str,
    pub message: &'static str,
}

fn error(code: &'static str, message: &'static str) -> SourceError {
    SourceError { code, message }
}

pub(crate) fn snapshot_evaluation(
    config: &Config,
    paths: Vec<String>,
) -> Result<Vec<SourceSnapshot>, SourceError> {
    let paths: Vec<_> = config
        .primary_cv_paths()
        .cloned()
        .chain(paths)
        .map(PathBuf::from)
        .collect();
    if config.uses_legacy_primary_cv() {
        return snapshot(config, &paths);
    }
    let mut seen = std::collections::HashSet::new();
    let mut authorized = authorize(config, &paths)?;
    if paths
        .iter()
        .zip(&authorized)
        .take(config.primary_cv_paths().count())
        .any(|(path, resolved)| !same_path(path, resolved))
    {
        return Err(primary_cv_path_changed());
    }
    authorized.retain(|path| seen.insert(display_path(path)));
    if authorized.len() > 64 {
        return Err(error("invalid", "Select at most 64 career-material files."));
    }
    capture(authorized)
}

pub(crate) fn authorize(config: &Config, paths: &[PathBuf]) -> Result<Vec<PathBuf>, SourceError> {
    let repository = Path::new(&config.repository);
    let selected: Vec<_> = config.all_career_material_paths().map(Path::new).collect();
    let mut authorized = Vec::with_capacity(paths.len());
    for requested in paths {
        let canonical = source_file(&requested.to_string_lossy()).map_err(|diagnostic| {
            error(diagnostic.status, "The requested source is missing, invalid, or unavailable. No snapshot was created.")
        })?;
        if !path_within(&canonical, repository)
            && !selected.iter().any(|path| same_path(path, &canonical))
        {
            return Err(error("denied", "The requested file is outside the saved source boundary. No source content was read."));
        }
        authorized.push(canonical);
    }
    Ok(authorized)
}

pub fn snapshot(config: &Config, paths: &[PathBuf]) -> Result<Vec<SourceSnapshot>, SourceError> {
    capture(authorize(config, paths)?)
}

pub(crate) fn snapshot_primary_cv(
    config: &Config,
    path: &str,
) -> Result<SourceSnapshot, SourceError> {
    let path = Path::new(path);
    let authorized = authorize(config, &[path.to_owned()])?;
    if !same_path(path, &authorized[0]) {
        return Err(primary_cv_path_changed());
    }
    Ok(capture(authorized)?.remove(0))
}

fn primary_cv_path_changed() -> SourceError {
    error(
        "denied",
        "The Primary CV path now resolves to a different file. Review the file chosen in Settings.",
    )
}

fn capture(authorized: Vec<PathBuf>) -> Result<Vec<SourceSnapshot>, SourceError> {
    let mut snapshots = Vec::with_capacity(authorized.len());
    for canonical in authorized {
        let file = File::open(&canonical).map_err(|_| {
            error(
                "unavailable",
                "An allowed source file could not be opened read-only. No snapshot was created.",
            )
        })?;
        let opened = opened_path(&file, &canonical).map_err(|_| {
            error(
                "unavailable",
                "An allowed source target could not be verified. No snapshot was created.",
            )
        })?;
        if !same_path(&opened, &canonical) {
            return Err(error(
                "denied",
                "A source path changed while it was being verified. No source content was read.",
            ));
        }
        let metadata = file.metadata().map_err(|_| {
            error(
                "unavailable",
                "Source metadata could not be read. No snapshot was created.",
            )
        })?;
        if !metadata.is_file() {
            return Err(error(
                "invalid",
                "Only regular source files can be snapshotted.",
            ));
        }
        if metadata.len() > MAX_SOURCE_BYTES {
            return Err(error(
                "too_large",
                "A source file exceeds the 16 MiB snapshot limit.",
            ));
        }
        let mut content = Vec::with_capacity(metadata.len() as usize);
        file.take(MAX_SOURCE_BYTES + 1)
            .read_to_end(&mut content)
            .map_err(|_| {
                error(
                    "unavailable",
                    "An allowed source file could not be read. No snapshot was created.",
                )
            })?;
        if content.len() as u64 > MAX_SOURCE_BYTES {
            return Err(error(
                "too_large",
                "A source file exceeds the 16 MiB snapshot limit.",
            ));
        }
        if snapshots
            .iter()
            .map(|snapshot: &SourceSnapshot| snapshot.byte_length)
            .sum::<u64>()
            + content.len() as u64
            > MAX_BATCH_BYTES
        {
            return Err(error(
                "too_large",
                "Selected sources exceed the 64 MiB snapshot batch limit.",
            ));
        }
        snapshots.push(SourceSnapshot {
            source_path: display_path(&canonical),
            byte_length: content.len() as u64,
            modified_unix_ms: metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .and_then(|duration| u64::try_from(duration.as_millis()).ok()),
            content,
        });
    }
    Ok(snapshots)
}

#[cfg(windows)]
fn opened_path(file: &File, _: &Path) -> std::io::Result<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED, VOLUME_NAME_DOS,
    };

    let handle = file.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
    let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
    let length = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, flags) };
    if length == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut buffer = vec![0_u16; length as usize + 1];
    let written = unsafe {
        GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, flags)
    };
    if written == 0 || written as usize >= buffer.len() {
        return Err(std::io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(
        &buffer[..written as usize],
    )))
}

#[cfg(not(windows))]
fn opened_path(_: &File, path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::{Config, Store};

    #[test]
    fn snapshots_only_saved_allowed_files_and_freezes_their_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("repository");
        let working = temp.path().join("working");
        let outside = temp.path().join("outside");
        std::fs::create_dir(&repository).unwrap();
        std::fs::create_dir(&working).unwrap();
        std::fs::create_dir(&outside).unwrap();
        let vault_file = repository.join("profile.md");
        let selected_file = outside.join("cv.md");
        let denied_file = outside.join("private.md");
        std::fs::write(&vault_file, b"vault snapshot").unwrap();
        std::fs::write(&selected_file, b"selected snapshot").unwrap();
        std::fs::write(&denied_file, b"SECRET denied bytes").unwrap();
        let config = Config {
            schema_version: 2,
            repository: repository.to_string_lossy().into_owned(),
            working_directory: working.to_string_lossy().into_owned(),
            career_material_paths: vec![selected_file.to_string_lossy().into_owned()],
            english_primary_cv_path: None,
            german_primary_cv_path: None,
            prepared_paragraphs_path: None,
            primary_cvs_configured: false,
            db_host: "127.0.0.1".into(),
            db_port: 5432,
            db_name: "disposable".into(),
            db_user: "test_user".into(),
            password_env: String::new(),
            decision_provider: crate::setup::DECISION_PROVIDER_JEV.into(),
            decision_endpoint: crate::setup::DECISION_ENDPOINT_JEV.into(),
            community_consent_endpoint: None,
            document_generator: crate::setup::default_document_generator(),
        };
        let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
        assert_eq!(store.save(&config).status, "ready");
        let saved = store.load().config.unwrap();

        let snapshots = snapshot(&saved, &[vault_file.clone(), selected_file.clone()]).unwrap();
        assert_eq!(snapshots[0].content, b"vault snapshot");
        assert_eq!(snapshots[1].content, b"selected snapshot");
        assert_eq!(snapshots[1].byte_length, 17);

        std::fs::write(&selected_file, b"changed").unwrap();
        std::fs::remove_file(&selected_file).unwrap();
        assert_eq!(snapshots[1].content, b"selected snapshot");

        let error = snapshot(&saved, &[denied_file]).unwrap_err();
        assert_eq!(error.code, "denied");
        assert!(!serde_json::to_string(&error).unwrap().contains("SECRET"));
    }

    #[test]
    fn rejects_traversal_and_link_escapes_without_writing_sources() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("repository");
        let outside = temp.path().join("outside");
        let working = temp.path().join("working");
        std::fs::create_dir(&repository).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::create_dir(&working).unwrap();
        let source = repository.join("readonly.md");
        let secret = outside.join("secret.md");
        std::fs::write(&source, b"unchanged").unwrap();
        std::fs::write(&secret, b"SECRET outside").unwrap();
        let mut permissions = std::fs::metadata(&source).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&source, permissions).unwrap();
        let link = repository.join("escape");
        crate::setup::tests::junction(&link, &outside);
        let config = Config {
            schema_version: 2,
            repository: repository
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            working_directory: working
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            career_material_paths: Vec::new(),
            english_primary_cv_path: None,
            german_primary_cv_path: None,
            prepared_paragraphs_path: None,
            primary_cvs_configured: false,
            db_host: "127.0.0.1".into(),
            db_port: 5432,
            db_name: "disposable".into(),
            db_user: "test_user".into(),
            password_env: String::new(),
            decision_provider: crate::setup::DECISION_PROVIDER_JEV.into(),
            decision_endpoint: crate::setup::DECISION_ENDPOINT_JEV.into(),
            community_consent_endpoint: None,
            document_generator: crate::setup::default_document_generator(),
        };

        assert_eq!(
            snapshot(&config, std::slice::from_ref(&source)).unwrap()[0].content,
            b"unchanged"
        );
        assert_eq!(std::fs::read(&source).unwrap(), b"unchanged");
        assert_eq!(
            snapshot(&config, &[repository.join("..\\outside\\secret.md")])
                .unwrap_err()
                .code,
            "invalid"
        );
        let escaped = snapshot(&config, &[link.join("secret.md")]).unwrap_err();
        assert_eq!(escaped.code, "denied");
        assert!(!serde_json::to_string(&escaped).unwrap().contains("SECRET"));
        let oversized = repository.join("oversized.bin");
        std::fs::File::create(&oversized)
            .unwrap()
            .set_len(MAX_SOURCE_BYTES + 1)
            .unwrap();
        assert_eq!(
            snapshot(&config, &[oversized]).unwrap_err().code,
            "too_large"
        );
    }
}
