use serde::{Deserialize, Serialize};
use sqlx::{postgres::PgConnectOptions, Connection, Executor, PgConnection};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

#[cfg(windows)]
mod local_directory;

pub(crate) fn default_opencode_executable() -> String {
    #[cfg(windows)]
    {
        let app_data = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(PathBuf::from)
                    .map(|path| path.join("AppData").join("Roaming"))
            })
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Default\AppData\Roaming"));
        app_data
            .join("npm")
            .join("node_modules")
            .join("opencode-ai")
            .join("bin")
            .join("opencode.exe")
            .to_string_lossy()
            .into_owned()
    }
    #[cfg(not(windows))]
    {
        "/usr/local/bin/opencode".into()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub repository: String,
    pub working_directory: String,
    #[serde(default)]
    pub opencode_executable: String,
    #[serde(default)]
    pub career_material_paths: Vec<String>,
    pub db_host: String,
    pub db_port: u16,
    pub db_name: String,
    pub db_user: String,
    pub password_env: String,
}

#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub id: &'static str,
    pub status: &'static str,
    pub message: &'static str,
}

fn diagnostic(id: &'static str, status: &'static str, message: &'static str) -> Diagnostic {
    Diagnostic {
        id,
        status,
        message,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loaded {
    pub config: Option<Config>,
    pub diagnostic: Diagnostic,
    pub default_opencode_executable: String,
}

pub struct Store {
    directory: PathBuf,
    webview_directory: PathBuf,
    lock: Mutex<()>,
}

fn config_error(status: &'static str, message: &'static str) -> Diagnostic {
    diagnostic("configuration", status, message)
}

/// Unsupported WebView2 profile overrides must fail closed before any window
/// starts. Returns true when the override variable carries a value.
pub fn webview_override_present(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

// Resolve existing ancestors before any mkdir, including junctions/symlinks.
fn resolved_destination(path: &Path) -> std::io::Result<PathBuf> {
    if path.exists() {
        return path.canonicalize();
    }
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    Ok(resolved_destination(parent)?
        .join(path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?))
}

fn directory(value: &str) -> Result<PathBuf, Diagnostic> {
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(config_error("invalid", "Choose absolute, existing repository and working directories. No source files will be opened."));
    }
    #[cfg(windows)]
    return local_directory::resolve(path);
    #[cfg(not(windows))]
    {
        match fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Err(config_error("invalid", "A configured path is a file, not a directory. Choose existing directories.")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(config_error("missing", "A configured directory is missing. Restore it or choose an existing directory and save again.")),
        Err(_) => return Err(config_error("unavailable", "A configured directory cannot be accessed. Check folder permissions and drive availability.")),
    }
        path.canonicalize().map_err(|_| config_error("unavailable", "Cannot resolve a configured directory. Check folder access and reconnect any local drive."))
    }
}

fn validate_opencode_executable(value: &str) -> Result<(), Diagnostic> {
    let path = Path::new(value);
    let expected = if cfg!(windows) {
        "opencode.exe"
    } else {
        "opencode"
    };
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        || !path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(expected))
    {
        return Err(config_error(
            "invalid",
            "Choose an absolute OpenCode executable path without parent traversal.",
        ));
    }
    Ok(())
}

pub(crate) fn resolve_opencode_executable(value: &str) -> Result<PathBuf, Diagnostic> {
    validate_opencode_executable(value)?;
    let resolved = source_file(value)?;
    validate_opencode_executable(&display_path(&resolved))?;
    Ok(resolved)
}

pub(crate) fn source_file(value: &str) -> Result<PathBuf, Diagnostic> {
    let path = Path::new(value);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(config_error("invalid", "Choose absolute, existing source files without parent traversal. No source content was read."));
    }
    #[cfg(windows)]
    return local_directory::resolve_file(path);
    #[cfg(not(windows))]
    {
        let metadata = fs::symlink_metadata(path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => config_error("missing", "A selected source file is missing. Restore it or update the saved source boundary."),
            _ => config_error("unavailable", "A selected source file cannot be accessed. Check file permissions and drive availability."),
        })?;
        if !metadata.is_file() && !metadata.file_type().is_symlink() {
            return Err(config_error(
                "invalid",
                "A selected source path is not a regular file.",
            ));
        }
        let canonical = path.canonicalize().map_err(|_| config_error("unavailable", "Cannot resolve a selected source file. Check file access and reconnect any local drive."))?;
        if !fs::metadata(&canonical).is_ok_and(|metadata| metadata.is_file()) {
            return Err(config_error(
                "invalid",
                "A selected source path is not a regular file.",
            ));
        }
        Ok(canonical)
    }
}

fn normalize(
    config: &Config,
    storage: &Path,
    webview_storage: &Path,
    saving: bool,
) -> Result<Config, Diagnostic> {
    let repository = directory(&config.repository)?;
    let working = directory(&config.working_directory)?;
    let opencode_executable = if config.opencode_executable.trim().is_empty() {
        String::new()
    } else {
        match resolve_opencode_executable(&config.opencode_executable) {
            Ok(path) => display_path(&path),
            Err(error) if error.status == "missing" => config.opencode_executable.clone(),
            Err(error) => return Err(config_error(error.status, "The OpenCode executable must resolve to a local regular file.")),
        }
    };
    if !saving
        && (!same_path(Path::new(&config.repository), &repository)
            || !same_path(Path::new(&config.working_directory), &working))
    {
        return Err(config_error("invalid", "A saved directory now resolves to a different target. Review and save the source boundary again."));
    }
    if path_within(&repository, &working) || path_within(&working, &repository) {
        return Err(config_error(
            "invalid",
            "The read-only repository and writable OpenCode working directory must not overlap.",
        ));
    }
    if config.career_material_paths.len() > 64 {
        return Err(config_error(
            "invalid",
            "Select at most 64 career-material files.",
        ));
    }
    let mut sources: Vec<PathBuf> = Vec::with_capacity(config.career_material_paths.len());
    for value in &config.career_material_paths {
        let source = source_file(value)?;
        if !saving && !same_path(Path::new(value), &source) {
            return Err(config_error("invalid", "A selected source now resolves to a different target. Review and save the source boundary again."));
        }
        if path_within(&source, &working) {
            return Err(config_error(
                "invalid",
                "Selected source files must stay outside the writable OpenCode working directory.",
            ));
        }
        if !sources.iter().any(|saved| same_path(saved, &source)) {
            sources.push(source);
        }
    }
    for storage in [storage, webview_storage] {
        let destination = resolved_destination(storage).map_err(|_| config_error("unavailable", "Cannot resolve an app persistence folder. Check configuration and WebView2 folder permissions and restart jobFinder."))?;
        if [&repository, &working]
            .iter()
            .any(|source| path_within(&destination, source) || path_within(source, &destination))
            || sources
                .iter()
                .any(|source| path_within(source, &destination))
        {
            return Err(config_error("invalid", "Configured directories must not overlap the app configuration or WebView2 data folders. Choose separate source and working directories; settings were not saved."));
        }
    }
    validate_database(config)?;
    let mut normalized = config.clone();
    normalized.repository = display_path(&repository);
    normalized.working_directory = display_path(&working);
    normalized.opencode_executable = opencode_executable;
    normalized.career_material_paths = sources
        .into_iter()
        .map(|path| display_path(&path))
        .collect();
    Ok(normalized)
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    comparable_path(left) == comparable_path(right)
}

pub(crate) fn path_within(path: &Path, root: &Path) -> bool {
    path.ancestors().any(|ancestor| same_path(ancestor, root))
}

fn comparable_path(path: &Path) -> &str {
    path.to_str()
        .unwrap_or("")
        .strip_prefix(r"\\?\")
        .unwrap_or(path.to_str().unwrap_or(""))
}

pub(crate) fn display_path(path: &Path) -> String {
    comparable_path(path).to_owned()
}

fn validate_database(config: &Config) -> Result<(), Diagnostic> {
    if !matches!(config.db_host.as_str(), "127.0.0.1" | "::1" | "localhost") || config.db_port == 0
    {
        return Err(config_error("invalid", "Use a loopback database host (127.0.0.1, ::1, localhost) and port 1-65535. Remote databases and connection URLs are rejected."));
    }
    if [&config.db_name, &config.db_user].iter().any(|value| {
        value.is_empty()
            || value.len() > 63
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }) {
        return Err(config_error("invalid", "Database and user names must be 1-63 ASCII letters, digits, underscores, or hyphens. Do not enter credentials or URLs."));
    }
    let env = &config.password_env;
    if !env.is_empty()
        && (env.len() > 128
            || !env.bytes().enumerate().all(|(i, b)| {
                b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
            }))
    {
        return Err(config_error("invalid", "Enter only a password environment-variable name (letters, digits, underscores; no leading digit), or leave it empty. Never enter the password itself."));
    }
    Ok(())
}

impl Store {
    pub fn new(directory: PathBuf, webview_directory: PathBuf) -> Self {
        Self {
            directory,
            webview_directory,
            lock: Mutex::new(()),
        }
    }

    pub fn load(&self) -> Loaded {
        let result = self
            .lock
            .lock()
            .map_err(|_| {
                config_error(
                    "unavailable",
                    "Configuration is busy after an internal failure. Restart jobFinder.",
                )
            })
            .and_then(|_guard| self.read());
        match result {
            Ok(config) => Loaded { config: Some(config), diagnostic: config_error("ready", "Saved nonsecret settings and directory boundaries are valid. Source contents have not been read."), default_opencode_executable: default_opencode_executable() },
            Err(diagnostic) => Loaded { config: None, diagnostic, default_opencode_executable: default_opencode_executable() },
        }
    }

    fn read(&self) -> Result<Config, Diagnostic> {
        let path = self.directory.join("config.json");
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                config_error("missing", "No saved configuration. Fill in local setup and select Save & check setup.")
            } else { config_error("unavailable", "Cannot read app configuration. Check folder permissions and restart jobFinder.") }
        })?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 16_384 {
            return Err(config_error("invalid", "Configuration must be a regular JSON file smaller than 16 KiB, not a link. Move the invalid file out of the app configuration folder and save again."));
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|file| file.take(16_385).read_to_end(&mut bytes))
            .map_err(|_| {
                config_error(
                    "unavailable",
                    "Cannot read saved settings. Check app configuration folder permissions.",
                )
            })?;
        let config = serde_json::from_slice(&bytes).map_err(|_| config_error("invalid", "Saved configuration is malformed or unsupported. Correct config.json in the app configuration folder, or replace it by saving valid setup settings."))?;
        normalize(&config, &self.directory, &self.webview_directory, false)
    }

    pub fn save(&self, config: &Config) -> Diagnostic {
        let Ok(_guard) = self.lock.lock() else {
            return config_error(
                "unavailable",
                "Configuration is busy after an internal failure. Restart jobFinder.",
            );
        };
        let config = match normalize(config, &self.directory, &self.webview_directory, true) {
            Ok(config) => config,
            Err(error) => return error,
        };
        let result = (|| -> std::io::Result<()> {
            let bytes = serde_json::to_vec_pretty(&config)?;
            if bytes.len() > 16_384 {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            fs::create_dir_all(&self.directory)?;
            let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
            file.write_all(&bytes)?;
            file.as_file().sync_all()?;
            file.persist(self.directory.join("config.json"))?;
            Ok(())
        })();
        match result {
            Ok(()) => config_error("ready", "Settings saved atomically outside configured directories. Checks use these saved settings."),
            Err(_) => config_error("unavailable", "Settings could not be replaced. Previous settings were not truncated. Check app configuration folder permissions, available disk space, and file locks."),
        }
    }
}

pub async fn migrations(config: Option<&Config>) -> Diagnostic {
    let Some(config) = config else {
        return diagnostic("migrations", "missing", "Save valid local settings before verifying Evaluation storage. Then start PostgreSQL and retry; embedded migrations apply automatically.");
    };
    match crate::storage::connect(config).await {
        Ok(pool) => {
            pool.close().await;
            diagnostic("migrations", "ready", "Evaluation storage is current. Embedded forward-only migrations were verified and any unapplied migrations were applied automatically.")
        }
        Err(error) if error.code == "missing" => diagnostic("migrations", "missing", "Evaluation storage credentials are missing. Set the saved password environment variable outside jobFinder, restart the app, then retry."),
        Err(error) if error.code == "invalid" => diagnostic("migrations", "invalid", "Evaluation storage settings were rejected before migration. Save valid loopback PostgreSQL settings, then retry."),
        Err(error) if error.code == "migration" => diagnostic("migrations", "invalid", "The Evaluation schema could not be verified or migrated. Back up the local database, verify schema ownership and free disk space, then retry; migrations only move forward."),
        Err(_) => diagnostic("migrations", "unavailable", "Evaluation storage is unavailable or recovery is still in progress. Start PostgreSQL, verify local resources, then retry; unapplied migrations will resume automatically."),
    }
}

pub async fn postgres(config: Option<&Config>) -> Diagnostic {
    let Some(config) = config else {
        return diagnostic("postgres", "missing", "Save valid local settings before checking PostgreSQL. Install/start a local PostgreSQL service and create the configured database and user yourself.");
    };
    let options = match postgres_options(config) {
        Ok(options) => options,
        Err(error) => return error,
    };
    check_postgres(&options).await
}

pub(crate) fn postgres_options(config: &Config) -> Result<PgConnectOptions, Diagnostic> {
    if validate_database(config).is_err() {
        return Err(diagnostic("postgres", "invalid", "Database settings were rejected before connecting. Use a loopback host, valid port, and nonsecret database/user names."));
    }
    let password = if config.password_env.is_empty() {
        String::new()
    } else {
        match std::env::var(&config.password_env) {
            Ok(value) if !value.is_empty() => value,
            _ => return Err(diagnostic("postgres", "missing", "The named password environment variable is missing or empty. Set it outside jobFinder, then restart the app so it inherits the value.")),
        }
    };
    if std::env::var_os("PGOPTIONS").is_some() {
        return Err(diagnostic("postgres", "invalid", "Inherited PGOPTIONS is not supported by this bounded setup check. Launch jobFinder without PGOPTIONS; only the saved connection settings are supported."));
    }
    // Pin the numeric host; never accept a user URL, use pgpass, or resolve localhost via DNS.
    let host = if config.db_host == "::1" {
        "::1"
    } else {
        "127.0.0.1"
    };
    Ok(PgConnectOptions::new_without_pgpass()
        .host(host)
        .port(config.db_port)
        .database(&config.db_name)
        .username(&config.db_user)
        .password(&password)
        .application_name("jobFinder")
        .ssl_mode(sqlx::postgres::PgSslMode::Disable))
}

async fn check_postgres(options: &PgConnectOptions) -> Diagnostic {
    let result = tokio::time::timeout(Duration::from_secs(4), async {
        let mut connection = PgConnection::connect_with(options).await?;
        connection.execute("SELECT 1").await?;
        connection.close().await
    })
    .await;
    match result {
        Ok(Ok(())) => diagnostic("postgres", "ready", "Local PostgreSQL connected and answered SELECT 1. This is a reachability check; the separate migration check verifies Evaluation storage."),
        Ok(Err(sqlx::Error::Database(error))) if error.code().is_some_and(|code| code.starts_with("08") || code.starts_with("53") || matches!(code.as_ref(), "57P01" | "57P02" | "57P03")) => diagnostic("postgres", "unavailable", "PostgreSQL is starting, recovering, shutting down, or unable to accept connections with current resources. Check the local service and available resources, then retry when it is ready. Server details are withheld."),
        Ok(Err(sqlx::Error::Database(_))) => diagnostic("postgres", "invalid", "PostgreSQL rejected the connection or check. Verify the database/user, password environment variable, and local authentication rules. Server details and credentials are not displayed."),
        _ => diagnostic("postgres", "unavailable", "Local PostgreSQL could not complete the check within four seconds or the connection failed. Start the service and verify the loopback port and local firewall, then retry."),
    }
}

#[cfg(test)]
pub(crate) mod tests;
