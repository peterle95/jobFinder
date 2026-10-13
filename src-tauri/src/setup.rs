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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    #[serde(default = "legacy_version")]
    pub schema_version: u8,
    pub repository: String,
    pub working_directory: String,
    #[serde(default)]
    pub career_material_paths: Vec<String>,
    pub db_host: String,
    pub db_port: u16,
    pub db_name: String,
    pub db_user: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password_env: String,
    /// Decision-engine transport identity. Untouched installs keep the
    /// hardcoded Jev path: provider "jev" with the TypeSafe endpoint.
    #[serde(default = "default_decision_provider")]
    pub decision_provider: String,
    #[serde(default = "default_decision_endpoint")]
    pub decision_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community_consent_endpoint: Option<String>,
}

/// Paid legacy provider. Saved Jev configurations keep working unchanged.
pub const DECISION_PROVIDER_JEV: &str = "jev";
/// Endpoint used when no provider is switched. Matches the hardcoded Jev path.
pub const DECISION_ENDPOINT_JEV: &str = "https://api.typesafe.ai/v1/systemone";
/// Free-tier hosted provider available after configuring an account endpoint.
pub const DECISION_PROVIDER_CLEF: &str = "clef-flash";
/// Default hosted endpoint. Replace ACCOUNT_ID with the Cloudflare account
/// holding the free-tier allocation; live checks stay opt-in, never in CI.
#[allow(dead_code)]
pub const DECISION_ENDPOINT_CLEF: &str =
    "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-flash";
/// Larger free-tier hosted provider on the same account allocation: better
/// binary judgment and faster per request, roughly 4x the Neurons per token.
pub const DECISION_PROVIDER_CLEF_OMNI: &str = "clef-omni";
/// Default larger-model endpoint. Same ACCOUNT_ID replacement as clef-flash.
#[allow(dead_code)]
pub const DECISION_ENDPOINT_CLEF_OMNI: &str =
    "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-omni";
/// Community provider selected only behind an explicit stored-data warning.
pub const DECISION_PROVIDER_LAYA: &str = "laya";
/// Community endpoint. Rate-limited per IP; requests may be stored.
/// Live checks stay opt-in, never in CI.
#[allow(dead_code)]
pub const DECISION_ENDPOINT_LAYA: &str = "https://api.laya.community/v1/systemone";
/// Offline fallback provider. Requires a decision-capable llama-server build
/// (see docs/local-sidecar.md), not an older chat-only server.
pub const DECISION_PROVIDER_LOCAL: &str = "local";
/// Default localhost endpoint for the local sidecar. No key is needed and no
/// career text leaves the machine on this Provider.
pub const DECISION_ENDPOINT_LOCAL: &str = "http://127.0.0.1:8080/v1/systemone";

fn default_decision_provider() -> String {
    DECISION_PROVIDER_JEV.into()
}

fn default_decision_endpoint() -> String {
    DECISION_ENDPOINT_JEV.into()
}

pub(crate) const COMMUNITY_CONSENT_MESSAGE: &str = "Accept the community stored-data warning in Settings for this exact endpoint before checking or evaluating.";

pub(crate) fn community_consent_valid(provider: &str, endpoint: &str, consent: Option<&str>) -> bool {
    let community_recipient = url::Url::parse(endpoint).is_ok_and(|url|
        url.host_str().is_some_and(|host| host.trim_end_matches('.') == "api.laya.community"));
    (provider != DECISION_PROVIDER_LAYA && !community_recipient)
        || (!endpoint.trim().is_empty() && consent == Some(endpoint))
}

/// Privacy line shown before a Provider is picked and alongside its Runs.
/// Hosted Providers receive selected career text; local-only keeps it on device.
#[allow(dead_code)]
pub fn provider_privacy(provider: &str) -> &'static str {
    if provider == DECISION_PROVIDER_JEV {
        "Jev hosted: selected career text and retrieved saved statements leave the device to TypeSafe; OpenCode is needed only for documents."
    } else if provider == DECISION_PROVIDER_CLEF || provider == DECISION_PROVIDER_CLEF_OMNI {
        "Free-tier hosted: selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets."
    } else if provider == DECISION_PROVIDER_LAYA {
        "Community endpoint: selected career text and retrieved saved statements leave the device to the community Provider, rate-limited per IP; requests may be stored. Avoid sensitive Career Materials."
    } else if provider == DECISION_PROVIDER_LOCAL {
        "Local-only: Career Materials stay on this device; no career text leaves the machine."
    } else {
        "Hosted: selected career text and retrieved saved statements leave the device to the configured Provider."
    }
}

fn legacy_version() -> u8 { 1 }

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
pub struct Loaded {
    pub config: Option<Config>,
    pub defaults: Config,
    pub diagnostic: Diagnostic,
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
    for persistence in [storage, webview_storage] {
        let destination = resolved_destination(persistence).map_err(|_| config_error("unavailable", "Cannot resolve an app persistence folder. Check configuration and WebView2 folder permissions and restart jobFinder."))?;
        if [&repository, &working]
            .iter()
            .any(|source| {
                let default_working = persistence == storage && same_path(source, &working)
                    && same_path(&working, &destination.join("working"));
                !default_working && (path_within(&destination, source) || path_within(source, &destination))
            })
            || sources
                .iter()
                .any(|source| path_within(source, &destination))
        {
            return Err(config_error("invalid", "Configured directories must not overlap the app configuration or WebView2 data folders. Choose separate source and working directories; settings were not saved."));
        }
    }
    validate_database(config)?;
    validate_decision_transport(config)?;
    let mut normalized = config.clone();
    if normalized.decision_provider.trim().is_empty() {
        normalized.decision_provider = default_decision_provider();
    }
    if normalized.decision_endpoint.trim().is_empty() {
        // An empty endpoint backfills to the selected Provider's default so
        // the local sidecar never inherits the hosted Jev path.
        normalized.decision_endpoint = if normalized.decision_provider == DECISION_PROVIDER_LOCAL {
            DECISION_ENDPOINT_LOCAL.into()
        } else {
            default_decision_endpoint()
        };
    }
    normalized.repository = display_path(&repository);
    if !community_consent_valid(&normalized.decision_provider, &normalized.decision_endpoint,
        normalized.community_consent_endpoint.as_deref()) {
        return Err(config_error("invalid", COMMUNITY_CONSENT_MESSAGE));
    }
    normalized.working_directory = display_path(&working);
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

pub(crate) fn is_local_endpoint(endpoint: &str) -> bool {
    endpoint.len() <= 2048 && url::Url::parse(endpoint).is_ok_and(|parsed| {
        matches!(parsed.scheme(), "http" | "https")
            && parsed.username().is_empty() && parsed.password().is_none()
            && parsed.query().is_none() && parsed.fragment().is_none()
            && parsed.host_str().is_some_and(|host| {
                matches!(host.trim_start_matches('[').trim_end_matches(']'),
                    "127.0.0.1" | "::1" | "localhost")
            })
    })
}

pub(crate) fn is_safe_decision_endpoint(endpoint: &str) -> bool {
    endpoint.len() <= 2048 && url::Url::parse(endpoint).is_ok_and(|parsed| {
        parsed.host_str().is_some()
            && (parsed.scheme() == "https"
                || (parsed.scheme() == "http" && is_local_endpoint(endpoint)))
    })
}

fn validate_decision_transport(config: &Config) -> Result<(), Diagnostic> {
    // Empty values backfill to the provider default in normalize; only non-empty values are validated here.
    if !config.decision_provider.is_empty()
        && (config.decision_provider.len() > 64
            || !config
                .decision_provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    {
        return Err(config_error("invalid", "Choose a valid decision-engine provider (letters, digits, underscores, hyphens)."));
    }
    if config.decision_provider == DECISION_PROVIDER_LOCAL
        && !config.decision_endpoint.is_empty()
        && config.decision_endpoint != "local"
    {
        // The local sidecar must stay on this device: only localhost URLs are
        // accepted so career text cannot leave the machine on this Provider.
        if !is_local_endpoint(&config.decision_endpoint) {
            return Err(config_error("invalid", "The local sidecar endpoint must stay on this device: use a localhost URL (127.0.0.1, ::1, localhost) or \"local\"."));
        }
        return Ok(());
    }
    if !config.decision_endpoint.is_empty() && config.decision_endpoint != "local" {
        if !is_safe_decision_endpoint(&config.decision_endpoint) {
            return Err(config_error("invalid", "Use HTTPS for remote decision-engine endpoints; HTTP is allowed only on localhost (127.0.0.1, ::1, localhost)."));
        }
    }
    Ok(())
}

fn validate_database(config: &Config) -> Result<(), Diagnostic> {
    if !matches!(config.schema_version, 1 | 2) || (config.schema_version == 2 && !config.password_env.is_empty()) {
        return Err(config_error("invalid", "Unsupported configuration version or legacy credential field. Use the OS credential manager setup."));
    }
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
    pub fn defaults(&self) -> Config {
        // Use the configured Jev service until the user explicitly sets up
        // another Provider. Clef's account-specific URL is only a template.
        Config {
            schema_version: 2,
            repository: String::new(),
            working_directory: display_path(&self.directory.join("working")),
            career_material_paths: Vec::new(),
            db_host: "127.0.0.1".into(), db_port: 5432,
            db_name: "jobfinder".into(), db_user: "jobfinder".into(),
            password_env: String::new(),
            decision_provider: default_decision_provider(),
            decision_endpoint: default_decision_endpoint(),
            community_consent_endpoint: None,
        }
    }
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
            Ok(config) => Loaded { defaults: self.defaults(), config: Some(config), diagnostic: config_error("ready", "Saved nonsecret settings and directory boundaries are valid. Source contents have not been read.") },
            Err(diagnostic) => Loaded { defaults: self.defaults(), config: None, diagnostic },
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
        let config: Config = serde_json::from_slice(&bytes).map_err(|_| config_error("invalid", "Saved configuration is malformed or unsupported. Correct config.json in the app configuration folder, or replace it by saving valid setup settings."))?;
        let mut config = normalize(&config, &self.directory, &self.webview_directory, false)?;
        if config.schema_version == 1 {
            migrate_credentials(&mut config)?;
            let backup = self.directory.join("config.json.bak");
            let backup_result = (|| -> std::io::Result<()> {
                let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
                file.write_all(&bytes)?;
                file.as_file().sync_all()?;
                match file.persist_noclobber(&backup) {
                    Ok(_) => Ok(()),
                    Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                        let metadata = fs::symlink_metadata(&backup)?;
                        if metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() == bytes.len() as u64 && fs::read(backup)? == bytes { Ok(()) }
                        else { Err(std::io::ErrorKind::AlreadyExists.into()) }
                    }
                    Err(error) => Err(error.error),
                }
            })();
            backup_result.map_err(|_| config_error("unavailable", "Cannot safely back up legacy configuration. Check config.json.bak and folder permissions; migration will retry."))?;
            self.write(&config).map_err(|_| config_error("unavailable", "Cannot replace legacy configuration; the backup and original settings are retained."))?;
        }
        Ok(config)
    }

    pub fn save(&self, config: &Config) -> Diagnostic {
        let Ok(_guard) = self.lock.lock() else {
            return config_error(
                "unavailable",
                "Configuration is busy after an internal failure. Restart jobFinder.",
            );
        };
        let mut candidate = config.clone();
        if candidate.working_directory.is_empty() { candidate.working_directory = self.defaults().working_directory; }
        let default_working = self.directory.join("working");
        if same_path(Path::new(&candidate.working_directory), &default_working) && !default_working.exists() {
            // Validate the source boundary against the destination before creating anything.
            let destination = match resolved_destination(&default_working) { Ok(path) => path, Err(_) => return config_error("unavailable", "Cannot resolve the default working directory.") };
            let repository = match directory(&candidate.repository) { Ok(path) => path, Err(error) => return error };
            if path_within(&destination, &repository) || path_within(&repository, &destination) {
                return config_error("invalid", "The repository must not overlap the default working directory.");
            }
            if fs::create_dir_all(&default_working).is_err() { return config_error("unavailable", "Cannot create the default working directory in app-data."); }
        }
        let mut config = match normalize(&candidate, &self.directory, &self.webview_directory, true) {
            Ok(config) => config,
            Err(error) => return error,
        };
        if let Err(error) = migrate_credentials(&mut config) { return error; }
        let result = self.write(&config);
        match result {
            Ok(()) => config_error("ready", "Settings saved atomically outside configured directories. Checks use these saved settings."),
            Err(_) => config_error("unavailable", "Settings could not be replaced. Previous settings were not truncated. Check app configuration folder permissions, available disk space, and file locks."),
        }
    }

    fn write(&self, config: &Config) -> std::io::Result<()> {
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
    }
}

fn migrate_credentials(config: &mut Config) -> Result<(), Diagnostic> {
    if config.schema_version == 1 {
        let password = legacy_password(config)?;
        crate::secrets::set(&crate::secrets::database(config), &password).map_err(|_| secret_error())?;
        config.password_env.clear();
        config.schema_version = 2;
    }
    Ok(())
}

fn secret_error() -> Diagnostic { diagnostic("postgres", "unavailable", "The OS credential manager is unavailable. Unlock it and retry; secrets are never saved in config.json.") }

fn legacy_password(config: &Config) -> Result<String, Diagnostic> {
    if config.password_env.is_empty() { return Ok(String::new()); }
    std::env::var(&config.password_env).ok().filter(|value| !value.is_empty()).ok_or_else(|| diagnostic("postgres", "missing", "The legacy password environment variable is missing. Restore it and restart once to migrate it into the OS credential manager."))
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
        Err(error) if error.code == "missing" => diagnostic("migrations", "missing", "Evaluation storage credentials are missing. Complete the one-time PostgreSQL setup to save application credentials in the OS credential manager, then retry."),
        Err(error) if error.code == "invalid" => diagnostic("migrations", "invalid", "Evaluation storage settings were rejected before migration. Save valid loopback PostgreSQL settings, then retry."),
        Err(error) if error.code == "migration" => diagnostic("migrations", "invalid", "The Evaluation schema could not be verified or migrated. Back up the local database, verify schema ownership and free disk space, then retry; migrations only move forward."),
        Err(_) => diagnostic("migrations", "unavailable", "Evaluation storage is unavailable or recovery is still in progress. Start PostgreSQL, verify local resources, then retry; unapplied migrations will resume automatically."),
    }
}

pub async fn postgres(config: Option<&Config>) -> Diagnostic {
    let Some(config) = config else {
        return diagnostic("postgres", "missing", "Save the repository and career materials first. Install/start PostgreSQL, then use the one-time administrator prompt to create the application role and database.");
    };
    let options = match postgres_options(config) {
        Ok(options) => options,
        Err(error) => return error,
    };
    check_postgres(&options).await
}

/// Only this explicit IPC action ever receives administrator credentials.
pub async fn provision(config: &Config, user: &str, password: &str) -> Diagnostic {
    use sqlx::ConnectOptions;
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_guard) = LOCK.try_lock() else {
        return diagnostic("postgres", "unavailable", "Database provisioning is already running. Wait and retry.");
    };
    if validate_database(config).is_err() || config.schema_version != 2
        || user.is_empty() || user.len() > 63 || password.len() > 4096
        || config.db_user == user || matches!(config.db_user.as_str(), "postgres" | "pg_signal_backend") {
        return diagnostic("postgres", "invalid", "Use a separate administrator and a dedicated non-administrator application role.");
    }
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        let account = crate::secrets::database(config);
        let saved = crate::secrets::get(&account).map_err(|_| ())?;
        let options = PgConnectOptions::new_without_pgpass()
            .host(if config.db_host == "::1" { "::1" } else { "127.0.0.1" })
            .port(config.db_port).database("postgres").username(user).password(password)
            .ssl_mode(sqlx::postgres::PgSslMode::Disable).disable_statement_logging();
        if std::env::var_os("PGOPTIONS").is_some() { return Err(()); }
        let mut connection = match PgConnection::connect_with(&options).await {
            Ok(connection) => connection,
            Err(sqlx::Error::Database(error)) if error.code().is_some_and(|code| code.starts_with("28")) => {
                return Ok(diagnostic("postgres", "invalid", "PostgreSQL rejected the administrator credentials. Check the username, password, and local authentication rules, then retry."));
            }
            Err(_) => return Err(()),
        };
        let superuser: bool = sqlx::query_scalar("SELECT rolsuper FROM pg_roles WHERE rolname = current_user")
            .fetch_one(&mut connection).await.map_err(|_| ())?;
        if !superuser { return Ok(diagnostic("postgres", "invalid", "This PostgreSQL account is not a superuser. Use a local administrator only for this one-time setup.")); }
        sqlx::query("SELECT pg_advisory_lock(718930204)").execute(&mut connection).await.map_err(|_| ())?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_roles WHERE rolname = $1)")
            .bind(&config.db_user).fetch_one(&mut connection).await.map_err(|_| ())?;
        if exists {
            // Never reset or adopt an unrelated existing role, even with superuser authority.
            let saved = saved.ok_or(())?;
            let elevated: bool = sqlx::query_scalar("SELECT rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member = pg_roles.oid) FROM pg_roles WHERE rolname = $1")
                .bind(&config.db_user).fetch_one(&mut connection).await.map_err(|_| ())?;
            if elevated { return Err(()); }
            let probe = options.clone().username(&config.db_user).password(&saved);
            PgConnection::connect_with(&probe).await.map_err(|_| ())?.close().await.map_err(|_| ())?;
        } else {
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).map_err(|_| ())?;
            let generated: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
            // Store first: interrupted provisioning can authenticate and resume without rotating a role.
            crate::secrets::set(&account, &generated)?;
            connection.execute(format!("CREATE ROLE \"{}\" LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS PASSWORD '{}'", config.db_user, generated).as_str()).await.map_err(|_| ())?;
        }
        let owner: Option<String> = sqlx::query_scalar("SELECT pg_get_userbyid(datdba)::text FROM pg_database WHERE datname = $1")
            .bind(&config.db_name).fetch_optional(&mut connection).await.map_err(|_| ())?;
        match owner {
            Some(owner) if owner != config.db_user => return Err(()),
            Some(_) => {}
            None => { connection.execute(format!("CREATE DATABASE \"{}\" OWNER \"{}\"", config.db_name, config.db_user).as_str()).await.map_err(|_| ())?; }
        }
        connection.close().await.map_err(|_| ())?;
        Ok::<Diagnostic, ()>(migrations(Some(config)).await)
    }).await;
    match result {
        Ok(Ok(result)) => result,
        _ => diagnostic("postgres", "unavailable", "Provisioning could not finish. Install/start PostgreSQL, check the administrator credentials and local port, and retry. Existing unrelated roles/databases are never overwritten. Saved application credentials allow interrupted setup to resume; administrator credentials are not retained."),
    }
}

pub(crate) fn postgres_options(config: &Config) -> Result<PgConnectOptions, Diagnostic> {
    if validate_database(config).is_err() {
        return Err(diagnostic("postgres", "invalid", "Database settings were rejected before connecting. Use a loopback host, valid port, and nonsecret database/user names."));
    }
    let password = if config.schema_version == 1 {
        legacy_password(config)?
    } else {
        crate::secrets::get(&crate::secrets::database(config)).map_err(|_| secret_error())?.ok_or_else(|| diagnostic("postgres", "missing", "Provision the local database using the one-time PostgreSQL administrator prompt."))?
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
        Ok(Err(sqlx::Error::Database(_))) => diagnostic("postgres", "invalid", "PostgreSQL rejected the connection or check. Verify the database/user, OS-stored credential, and local authentication rules. Server details and credentials are not displayed."),
        _ => diagnostic("postgres", "unavailable", "Local PostgreSQL could not complete the check within four seconds or the connection failed. Start the service and verify the loopback port and local firewall, then retry."),
    }
}

#[cfg(test)]
pub(crate) mod tests;
