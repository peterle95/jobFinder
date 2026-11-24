use super::*;

pub(crate) fn fixture(root: &Path) -> Config {
    let repository = root.join("sources");
    let working = root.join("working");
    fs::create_dir_all(&repository).unwrap();
    fs::create_dir_all(&working).unwrap();
    Config {
        schema_version: 2,
        repository: repository.to_string_lossy().into_owned(),
        working_directory: working.to_string_lossy().into_owned(),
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
        decision_provider: super::default_decision_provider(),
        decision_endpoint: super::default_decision_endpoint(),
        community_consent_endpoint: None,
        document_generator: super::default_document_generator(),
    }
}

#[test]
fn saving_primary_cvs_warns_but_keeps_the_config_and_omits_empty_fields() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    let german = Path::new(&config.repository).join("first.md");
    let ambiguous = Path::new(&config.repository).join("second.md");
    fs::write(
        &german,
        "## Berufserfahrung\n- Entwicklung von Rust Diensten.\n",
    )
    .unwrap();
    fs::write(&ambiguous, "# Nora Linden\n- Rust\n").unwrap();
    config.english_primary_cv_path = Some(german.to_string_lossy().into_owned());
    config.german_primary_cv_path = Some(String::new());
    config.career_material_paths = vec![ambiguous.to_string_lossy().into_owned()];
    let result = store.save(&config);
    assert_eq!(result.status, "ready");
    assert!(result
        .message
        .contains("Warning: The English Primary CV looks German."));
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.path().join("app/config.json")).unwrap()).unwrap();
    assert_eq!(saved["schemaVersion"], 2);
    assert!(saved.get("germanPrimaryCvPath").is_none());
    assert!(saved.get("primaryCvsConfigured").is_none());
    assert_eq!(
        store.load().config.unwrap().english_primary_cv_path,
        config.english_primary_cv_path
    );

    config.english_primary_cv_path = Some(ambiguous.to_string_lossy().into_owned());
    let result = store.save(&config);
    assert_eq!(result.status, "ready");
    assert!(!result.message.contains("Warning"));
    config.english_primary_cv_path = None;
    config.primary_cvs_configured = true;
    assert_eq!(store.save(&config).status, "ready");
    let loaded = store.load().config.unwrap();
    assert!(!loaded.uses_legacy_primary_cv());
    assert_eq!(loaded.career_material_paths, config.career_material_paths);
}

#[cfg(windows)]
pub(crate) fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference = 'Stop'; New-Item -ItemType Junction -Path $env:JOBFINDER_TEST_LINK -Target $env:JOBFINDER_TEST_TARGET | Out-Null"])
        .env("JOBFINDER_TEST_LINK", link)
        .env("JOBFINDER_TEST_TARGET", target)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "Creating disposable local junction failed"
    );
}

#[test]
fn new_users_start_on_gemini_without_an_account_placeholder() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let defaults = store.defaults();
    assert_eq!(defaults.decision_provider, super::DECISION_PROVIDER_GEMINI);
    assert_eq!(defaults.decision_endpoint, super::DECISION_ENDPOINT_GEMINI);
    assert!(!defaults.decision_endpoint.contains("ACCOUNT_ID"));
    assert!(super::provider_privacy(&defaults.decision_provider).contains("leave the device"));
    // Saved provider selections keep working unchanged.
    assert_eq!(super::default_decision_provider(), "gemini");
}

#[test]
fn remote_plaintext_endpoints_cannot_be_saved_or_loaded() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    assert_eq!(store.save(&config).status, "ready");
    let saved = fs::read(store.directory.join("config.json")).unwrap();
    for provider in [
        DECISION_PROVIDER_JEV,
        DECISION_PROVIDER_CLEF,
        DECISION_PROVIDER_LAYA,
        "custom",
    ] {
        for endpoint in [
            "http://example.com/v1/systemone",
            "http://192.168.1.5:8080/v1/systemone",
            "http://localhost.example/v1/systemone",
        ] {
            config.decision_provider = provider.into();
            config.decision_endpoint = endpoint.into();
            config.community_consent_endpoint = Some(endpoint.into());
            assert_eq!(
                store.save(&config).status,
                "invalid",
                "accepted {provider}: {endpoint}"
            );
            assert_eq!(
                fs::read(store.directory.join("config.json")).unwrap(),
                saved
            );
        }
    }
    fs::write(
        store.directory.join("config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    assert!(
        store.load().config.is_none(),
        "manually edited plaintext settings must fail closed"
    );
}

#[test]
fn https_and_loopback_http_endpoints_remain_supported() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    for endpoint in [
        "https://example.com/v1/systemone",
        "http://127.0.0.1:8080/v1/systemone",
        "http://[::1]:8080/v1/systemone",
        "http://localhost:8080/v1/systemone",
    ] {
        config.decision_endpoint = endpoint.into();
        assert_eq!(store.save(&config).status, "ready", "rejected {endpoint}");
        assert_eq!(store.load().config.unwrap().decision_endpoint, endpoint);
    }
}

#[test]
fn decision_engine_transport_defaults_to_gemini_alongside_the_hardcoded_path() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let config = fixture(temp.path());
    assert_eq!(store.save(&config).status, "ready");
    let saved = serde_json::to_value(store.load().config.unwrap()).unwrap();
    assert_eq!(saved["decisionProvider"], serde_json::json!("gemini"));
    assert_eq!(
        saved["decisionEndpoint"],
        serde_json::json!("https://generativelanguage.googleapis.com/v1beta/decisions")
    );
}

#[test]
fn local_decision_endpoint_saves_for_on_device_runs() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    config.decision_provider = "local".into();
    config.decision_endpoint = "local".into();
    assert_eq!(store.save(&config).status, "ready");
    let saved = store.load().config.unwrap();
    assert_eq!(saved.decision_provider, "local");
    assert_eq!(saved.decision_endpoint, DECISION_ENDPOINT_LOCAL);
}

#[test]
fn community_endpoint_discloses_storage_and_saves() {
    let privacy = super::provider_privacy(super::DECISION_PROVIDER_LAYA);
    assert!(
        privacy.contains("stor"),
        "community privacy must disclose storage: {privacy}"
    );
    assert!(
        privacy.contains("rate-limit"),
        "community privacy must disclose per-IP rate limiting: {privacy}"
    );
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    config.decision_provider = super::DECISION_PROVIDER_LAYA.into();
    config.decision_endpoint = super::DECISION_ENDPOINT_LAYA.into();
    assert_eq!(store.save(&config).status, "invalid");
    fs::create_dir_all(&store.directory).unwrap();
    fs::write(
        store.directory.join("config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    assert!(
        store.load().config.is_none(),
        "manually seeded legacy community config must fail closed"
    );
    config.community_consent_endpoint = Some(config.decision_endpoint.clone());
    assert_eq!(store.save(&config).status, "ready");
    let saved = store.load().config.unwrap();
    assert_eq!(saved.decision_provider, super::DECISION_PROVIDER_LAYA);
    assert_eq!(saved.decision_endpoint, super::DECISION_ENDPOINT_LAYA);
    assert_eq!(
        saved.community_consent_endpoint,
        config.community_consent_endpoint
    );
    let saved_bytes = fs::read(store.directory.join("config.json")).unwrap();
    config.decision_endpoint = "https://another-community.example/v1/systemone".into();
    assert_eq!(
        store.save(&config).status,
        "invalid",
        "consent must bind to the recipient"
    );
    assert_eq!(
        fs::read(store.directory.join("config.json")).unwrap(),
        saved_bytes
    );
    fs::write(
        store.directory.join("config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    assert!(
        store.load().config.is_none(),
        "load must reject a changed recipient too"
    );
    config.decision_provider = "jev".into();
    config.decision_endpoint = "https://API.LAYA.COMMUNITY:443/v1/systemone".into();
    config.community_consent_endpoint = None;
    assert_eq!(
        store.save(&config).status,
        "invalid",
        "URL spelling/provider label cannot bypass community consent"
    );
}

#[test]
fn local_provider_defaults_to_localhost_and_rejects_off_device_endpoints() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    // An empty endpoint backfills to the localhost sidecar default, never the hosted path.
    let mut config = fixture(temp.path());
    config.decision_provider = super::DECISION_PROVIDER_LOCAL.into();
    config.decision_endpoint.clear();
    assert_eq!(store.save(&config).status, "ready");
    assert_eq!(
        store.load().config.unwrap().decision_endpoint,
        super::DECISION_ENDPOINT_LOCAL
    );
    // Off-device endpoints fail closed so career text cannot leave the machine.
    for endpoint in [
        "https://example.com/v1/systemone",
        "http://192.168.1.5:8080/v1/systemone",
    ] {
        let mut off_device = config.clone();
        off_device.decision_endpoint = endpoint.into();
        assert_eq!(
            store.save(&off_device).status,
            "invalid",
            "accepted {endpoint}"
        );
    }
    // Loopback URLs still save.
    let mut loopback = config.clone();
    loopback.decision_endpoint = "http://localhost:8080/v1/systemone".into();
    assert_eq!(store.save(&loopback).status, "ready");
}

#[test]
fn config_roundtrip_replacement_and_rejected_write_preserve_sources() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    assert_eq!(store.load().diagnostic.status, "missing");
    assert!(!store.directory.exists(), "Loading must not create storage");
    assert_eq!(store.save(&config).status, "ready");
    config.db_name = "replacement".into();
    assert_eq!(store.save(&config).status, "ready");
    assert_eq!(
        Store::new(store.directory.clone(), store.webview_directory.clone())
            .load()
            .config,
        Some(config.clone())
    );
    let saved = fs::read(store.directory.join("config.json")).unwrap();
    config.repository = temp.path().to_string_lossy().into_owned();
    assert_eq!(store.save(&config).status, "invalid");
    assert_eq!(
        saved,
        fs::read(store.directory.join("config.json")).unwrap()
    );
    for name in ["sources", "working"] {
        assert_eq!(fs::read_dir(temp.path().join(name)).unwrap().count(), 0);
    }
    let unsafe_store = Store::new(
        temp.path().join("sources").join("nested").join("app"),
        temp.path().join("webview"),
    );
    assert_eq!(unsafe_store.save(&fixture(temp.path())).status, "invalid");
    assert!(!unsafe_store.directory.exists());
}

#[test]
fn legacy_config_loads_with_an_empty_source_allowlist() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let config = fixture(temp.path());
    fs::create_dir_all(&store.directory).unwrap();
    let mut legacy = serde_json::to_value(&config).unwrap();
    legacy.as_object_mut().unwrap().remove("schemaVersion");
    legacy["passwordEnv"] = "".into();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("careerMaterialPaths");
    fs::write(
        store.directory.join("config.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    assert_eq!(
        store.load().config.unwrap().career_material_paths,
        Vec::<String>::new()
    );
}

#[test]
fn default_working_directory_is_created_without_broadening_persistence_boundaries() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let source = fixture(temp.path());
    let mut config = store.defaults();
    config.repository = source.repository;
    config.working_directory.clear();
    assert_eq!(store.save(&config).status, "ready");
    let saved = store.load().config.unwrap();
    assert!(same_path(
        Path::new(&saved.working_directory),
        &store.directory.join("working")
    ));
    assert_eq!(saved.db_user, "jobfinder");
    assert!(!fs::read_to_string(store.directory.join("config.json"))
        .unwrap()
        .contains("passwordEnv"));
    config.working_directory = display_path(&store.directory);
    assert_eq!(store.save(&config).status, "invalid");
    config.working_directory = saved.working_directory;
    config.repository = display_path(&store.directory);
    assert_eq!(store.save(&config).status, "invalid");
}

#[test]
fn legacy_migration_keeps_one_backup_and_moves_password_to_secret_store() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    config.schema_version = 1;
    config.db_name = "legacy_migration".into();
    config.password_env = "JOBFINDER_TEST_LEGACY_SECRET".into();
    std::env::set_var(&config.password_env, "migration-secret");
    let mut legacy = serde_json::to_value(&config).unwrap();
    legacy.as_object_mut().unwrap().remove("schemaVersion");
    let original = serde_json::to_vec(&legacy).unwrap();
    fs::create_dir_all(&store.directory).unwrap();
    fs::write(store.directory.join("config.json"), &original).unwrap();
    let migrated = store.load().config.unwrap();
    std::env::remove_var(&config.password_env);
    assert_eq!(migrated.schema_version, 2);
    assert!(migrated.password_env.is_empty());
    assert_eq!(
        crate::secrets::get(&crate::secrets::database(&migrated))
            .unwrap()
            .as_deref(),
        Some("migration-secret")
    );
    assert_eq!(
        fs::read(store.directory.join("config.json.bak")).unwrap(),
        original
    );
    assert_eq!(store.load().config, Some(migrated));
    assert_eq!(
        fs::read(store.directory.join("config.json.bak")).unwrap(),
        original
    );
    let disk = fs::read_to_string(store.directory.join("config.json")).unwrap();
    assert!(!disk.contains("migration-secret"));
    assert!(!disk.contains("passwordEnv"));
}

#[test]
fn missing_legacy_secret_preserves_original_without_backup_or_partial_migration() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    config.schema_version = 1;
    config.password_env = "JOBFINDER_ABSENT_MIGRATION_SECRET".into();
    let original = serde_json::to_vec(&config).unwrap();
    fs::create_dir_all(&store.directory).unwrap();
    fs::write(store.directory.join("config.json"), &original).unwrap();
    assert_eq!(store.load().diagnostic.status, "missing");
    assert_eq!(
        fs::read(store.directory.join("config.json")).unwrap(),
        original
    );
    assert!(!store.directory.join("config.json.bak").exists());
}

#[tokio::test]
async fn provisioning_creates_a_limited_role_resumes_and_migrates() {
    let Ok(url) = std::env::var("JOBFINDER_TEST_DATABASE_URL") else {
        eprintln!(
            "SKIP: JOBFINDER_TEST_DATABASE_URL is not set; provisioning integration was not run."
        );
        return;
    };
    let parsed = url::Url::parse(&url).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let mut config = fixture(temp.path());
    config.db_host = parsed.host_str().unwrap().into();
    config.db_port = parsed.port().unwrap_or(5432);
    config.db_name = format!(
        "jf_setup_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    config.db_user = config.db_name.clone();
    let mut admin = PgConnection::connect(&url).await.unwrap();
    let test_config = config.clone();
    let result = async move {
        let config = test_config;
        if parsed.password().is_some() {
            let rejected = provision(&config, parsed.username(), "wrong-disposable-password").await;
            assert_eq!(rejected.status, "invalid");
            assert!(crate::secrets::get(&crate::secrets::database(&config))
                .unwrap()
                .is_none());
        }
        let ready = provision(&config, parsed.username(), parsed.password().unwrap_or("")).await;
        assert_eq!(ready.status, "ready", "{}", ready.message);
        let password = crate::secrets::get(&crate::secrets::database(&config))
            .unwrap()
            .unwrap();
        assert_eq!(password.len(), 64);
        let elevated: bool = sqlx::query_scalar("SELECT rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls FROM pg_roles WHERE rolname = $1")
            .bind(&config.db_user).fetch_one(&mut admin).await.unwrap();
        assert!(!elevated);
        // Remove only the disposable database, leaving the role/secret as an interrupted setup would.
        admin
            .execute(format!("DROP DATABASE \"{}\" WITH (FORCE)", config.db_name).as_str())
            .await
            .unwrap();
        assert_eq!(
            provision(&config, parsed.username(), parsed.password().unwrap_or(""))
                .await
                .status,
            "ready"
        );
        assert_eq!(
            crate::secrets::get(&crate::secrets::database(&config))
                .unwrap()
                .unwrap(),
            password
        );
        assert_eq!(
            provision(&config, parsed.username(), parsed.password().unwrap_or(""))
                .await
                .status,
            "ready"
        );
        assert_eq!(migrations(Some(&config)).await.status, "ready");
        let mut unrelated = config.clone();
        unrelated.db_name.push_str("_other");
        assert_eq!(
            provision(
                &unrelated,
                parsed.username(),
                parsed.password().unwrap_or("")
            )
            .await
            .status,
            "unavailable"
        );
        assert_eq!(
            provision(&config, &config.db_user, &password).await.status,
            "invalid"
        );
    };
    // Capture assertions so cleanup still runs on regression failures.
    let outcome = tokio::spawn(result).await;
    let mut cleanup = PgConnection::connect(&url).await.unwrap();
    cleanup
        .execute(
            format!(
                "DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)",
                config.db_name
            )
            .as_str(),
        )
        .await
        .unwrap();
    cleanup
        .execute(format!("DROP ROLE IF EXISTS \"{}\"", config.db_user).as_str())
        .await
        .unwrap();
    cleanup.close().await.unwrap();
    outcome.unwrap();
}

#[cfg(windows)]
#[test]
fn saved_source_target_changes_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let selected = temp.path().join("selected");
    let outside = temp.path().join("outside");
    fs::create_dir(&selected).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(selected.join("cv.md"), b"allowed").unwrap();
    fs::write(outside.join("cv.md"), b"SECRET replacement").unwrap();
    let mut config = fixture(temp.path());
    config.career_material_paths = vec![selected.join("cv.md").to_string_lossy().into_owned()];
    assert_eq!(store.save(&config).status, "ready");
    fs::remove_file(selected.join("cv.md")).unwrap();
    fs::remove_dir(&selected).unwrap();
    junction(&selected, &outside);
    let loaded = store.load();
    assert!(loaded.config.is_none());
    assert_eq!(loaded.diagnostic.status, "invalid");
    assert!(!serde_json::to_string(&loaded).unwrap().contains("SECRET"));
}

#[cfg(windows)]
#[test]
fn canonical_path_comparison_does_not_broaden_case_sensitive_boundaries() {
    assert!(!same_path(Path::new(r"C:\Career"), Path::new(r"C:\career")));
    assert!(same_path(
        Path::new(r"\\?\C:\Career"),
        Path::new(r"C:\Career")
    ));
}

#[test]
fn malformed_unknown_secret_fields_and_unsupported_paths_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let mut config = fixture(temp.path());
    assert_eq!(store.save(&config).status, "ready");
    fs::write(store.directory.join("config.json"), b"{broken SECRET").unwrap();
    let loaded = store.load();
    assert!(loaded.config.is_none());
    assert_eq!(loaded.diagnostic.status, "invalid");
    assert!(!serde_json::to_string(&loaded).unwrap().contains("SECRET"));
    let mut json = serde_json::to_value(&config).unwrap();
    json["password"] = "SECRET".into();
    fs::write(
        store.directory.join("config.json"),
        serde_json::to_vec(&json).unwrap(),
    )
    .unwrap();
    assert_eq!(store.load().diagnostic.status, "invalid");
    config.repository = "relative".into();
    assert_eq!(store.save(&config).status, "invalid");
    config.repository = temp.path().join("absent").to_string_lossy().into_owned();
    assert_eq!(store.save(&config).status, "missing");
    config.repository = store
        .directory
        .join("config.json")
        .to_string_lossy()
        .into_owned();
    assert_eq!(store.save(&config).status, "invalid");
    #[cfg(windows)]
    {
        config.repository = r"\\server\share".into();
        assert_eq!(store.save(&config).status, "invalid");
    }
}

#[test]
fn write_failure_does_not_truncate_or_leave_temporary_files() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let config = fixture(temp.path());
    fs::create_dir_all(store.directory.join("config.json")).unwrap();
    fs::write(store.directory.join("config.json").join("sentinel"), "keep").unwrap();
    assert_eq!(store.save(&config).status, "unavailable");
    assert_eq!(
        fs::read_to_string(store.directory.join("config.json").join("sentinel")).unwrap(),
        "keep"
    );
    assert_eq!(fs::read_dir(&store.directory).unwrap().count(), 1);
}

#[test]
fn webview_profile_override_is_rejected_without_reading_its_value() {
    assert!(!webview_override_present(None));
    assert!(!webview_override_present(Some(std::ffi::OsStr::new(""))));
    assert!(webview_override_present(Some(std::ffi::OsStr::new(
        "C:\\career-materials"
    ))));
}

#[tokio::test]
async fn database_rejects_remote_urls_and_missing_secrets_before_io() {
    let temp = tempfile::tempdir().unwrap();
    let mut config = fixture(temp.path());
    assert_eq!(postgres(None).await.status, "missing");
    for host in [
        "example.com",
        "127.0.0.2",
        "localhost.evil",
        "postgres://user:SECRET@remote/db",
    ] {
        config.db_host = host.into();
        let result = postgres(Some(&config)).await;
        assert_eq!(result.status, "invalid");
        assert!(!serde_json::to_string(&result).unwrap().contains("SECRET"));
    }
    config.db_host = "localhost".into();
    config.schema_version = 1;
    config.password_env = format!("JOBFINDER_MISSING_{}", std::process::id());
    assert_eq!(postgres(Some(&config)).await.status, "missing");
    assert_eq!(migrations(Some(&config)).await.status, "missing");
    config.password_env = "not a variable:SECRET".into();
    assert_eq!(postgres(Some(&config)).await.status, "invalid");
    let migration = migrations(Some(&config)).await;
    assert_eq!(migration.status, "invalid");
    assert!(!serde_json::to_string(&migration)
        .unwrap()
        .contains("SECRET"));
    assert_eq!(migrations(None).await.status, "missing");
    assert!(migrations(None).await.message.contains("automatically"));
}

#[tokio::test]
async fn disposable_non_postgres_listener_reports_unavailable_without_raw_errors() {
    let result = fake_postgres(b"SECRET-not-postgres").await;
    assert_eq!(result.status, "unavailable");
    assert!(!serde_json::to_string(&result).unwrap().contains("SECRET"));
}

async fn fake_postgres(response: &[u8]) -> Diagnostic {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let options = PgConnectOptions::new_without_pgpass()
        .host("127.0.0.1")
        .port(listener.local_addr().unwrap().port())
        .username("disposable")
        .database("disposable")
        .password("")
        .ssl_mode(sqlx::postgres::PgSslMode::Disable);
    let server = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let length = socket.read_u32().await.unwrap();
        assert!((8..=16384).contains(&length));
        let mut startup = vec![0; length as usize - 4];
        socket.read_exact(&mut startup).await.unwrap();
        socket.write_all(response).await.unwrap();
    };
    // Exercise the same sqlx connection/error seam without production's PGOPTIONS guard.
    // Both futures are bounded and dropped together, even if no connection is attempted.
    let (_, result) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, check_postgres(&options))
    })
    .await
    .expect("Disposable PostgreSQL fixture timed out");
    result
}

#[tokio::test]
async fn postgres_error_responses_distinguish_availability_from_invalid_authentication() {
    for (code, expected) in [
        ("57P03", "unavailable"),
        ("57P01", "unavailable"),
        ("57P02", "unavailable"),
        ("08006", "unavailable"),
        ("53300", "unavailable"),
        ("28P01", "invalid"),
        ("28000", "invalid"),
    ] {
        let body = format!("SFATAL\0C{code}\0MSECRET server details\0\0");
        let mut response = vec![b'E'];
        response.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
        response.extend_from_slice(body.as_bytes());
        let result = fake_postgres(&response).await;
        assert_eq!(result.status, expected, "SQLSTATE {code}");
        assert!(!serde_json::to_string(&result).unwrap().contains("SECRET"));
    }
}

#[test]
fn config_rejects_webview_folder_ancestors_and_descendants_on_save_and_reload() {
    let temp = tempfile::tempdir().unwrap();
    let webview = temp.path().join("local-data").join("app");
    fs::create_dir_all(webview.join("profile")).unwrap();
    let store = Store::new(temp.path().join("config"), webview.clone());
    let config = fixture(temp.path());
    assert_eq!(store.save(&config).status, "ready");
    let original = fs::read(store.directory.join("config.json")).unwrap();
    for path in [
        &webview,
        &temp.path().join("local-data"),
        &webview.join("profile"),
    ] {
        for repository in [true, false] {
            let mut invalid = config.clone();
            if repository {
                invalid.repository = path.to_string_lossy().into_owned();
            } else {
                invalid.working_directory = path.to_string_lossy().into_owned();
            }
            assert_eq!(store.save(&invalid).status, "invalid");
            assert_eq!(
                fs::read(store.directory.join("config.json")).unwrap(),
                original
            );
            fs::write(
                store.directory.join("config.json"),
                serde_json::to_vec(&invalid).unwrap(),
            )
            .unwrap();
            assert_eq!(store.load().diagnostic.status, "invalid");
            assert!(store.load().config.is_none());
            fs::write(store.directory.join("config.json"), &original).unwrap();
        }
    }
    let missing_webview = Store::new(
        temp.path().join("config"),
        temp.path().join("sources").join("not-created"),
    );
    assert_eq!(missing_webview.save(&config).status, "invalid");
    assert!(!missing_webview.webview_directory.exists());
}

#[test]
fn document_generator_defaults_round_trips_and_rejects_unknown_values() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().join("app"), temp.path().join("webview"));
    let path = store.directory.join("config.json");
    let written =
        || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    let mut config = fixture(temp.path());
    // ADR 0011: the built-in algorithm is the default Document Generator, so an
    // installation whose file predates the field switches to it on upgrade.
    assert_eq!(DEFAULT_DOCUMENT_GENERATOR, "algorithm");
    assert_eq!(
        store.defaults().document_generator,
        DEFAULT_DOCUMENT_GENERATOR
    );
    // The default is not written, so older builds can still read the file.
    assert_eq!(store.save(&config).status, "ready");
    assert!(written().get("documentGenerator").is_none());
    assert_eq!(
        store.load().config.unwrap().document_generator,
        DEFAULT_DOCUMENT_GENERATOR
    );
    for generator in ["algorithm", "opencode"] {
        config.document_generator = generator.into();
        assert_eq!(store.save(&config).status, "ready");
        let file = written();
        if generator == DEFAULT_DOCUMENT_GENERATOR {
            assert!(file.get("documentGenerator").is_none());
        } else {
            assert_eq!(file["documentGenerator"], generator);
        }
        assert_eq!(store.load().config.unwrap().document_generator, generator);
    }
    let saved = fs::read(&path).unwrap();
    for unknown in ["", "gpt", "Algorithm", "local"] {
        config.document_generator = unknown.into();
        assert_eq!(store.save(&config).status, "invalid", "saved {unknown:?}");
        assert_eq!(fs::read(&path).unwrap(), saved);
    }
    let mut edited = serde_json::to_value(&fixture(temp.path())).unwrap();
    edited["documentGenerator"] = "gpt".into();
    fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
    assert!(
        store.load().config.is_none(),
        "a manually edited unknown generator must fail closed"
    );
}
