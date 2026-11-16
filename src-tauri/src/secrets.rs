//! Secrets never cross the read-config IPC boundary or enter config.json.
pub const JEV: &str = "jev-api-key";
pub const GEMINI: &str = "gemini-api-key";
pub const CLEF: &str = "clef-flash-api-key";
static SERVICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn initialize(identifier: String) {
    let _ = SERVICE.set(identifier);
}

#[cfg(not(test))]
fn entry(account: &str) -> Result<keyring::Entry, ()> {
    keyring::Entry::new(
        SERVICE
            .get()
            .map(String::as_str)
            .unwrap_or("local.jobfinder.desktop"),
        account,
    )
    .map_err(|_| ())
}

pub fn database(config: &crate::setup::Config) -> String {
    format!(
        "postgres:{}:{}:{}:{}",
        if config.db_host == "localhost" {
            "127.0.0.1"
        } else {
            &config.db_host
        },
        config.db_port,
        config.db_name,
        config.db_user
    )
}

#[cfg(not(test))]
pub fn get(account: &str) -> Result<Option<String>, ()> {
    match entry(account)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(()),
    }
}

#[cfg(not(test))]
pub fn set(account: &str, value: &str) -> Result<(), ()> {
    entry(account)?.set_password(value).map_err(|_| ())
}

pub fn jev() -> Result<Option<String>, ()> {
    if let Some(key) = get(JEV)? {
        return Ok(Some(key));
    }
    // Import the old environment-based setup once; subsequent reads use the OS store.
    match std::env::var("JEV_API")
        .ok()
        .filter(|key| !key.trim().is_empty())
    {
        Some(key) => {
            set(JEV, &key)?;
            Ok(Some(key))
        }
        None => Ok(None),
    }
}

pub fn gemini() -> Result<Option<String>, ()> {
    if let Some(key) = get(GEMINI)? {
        return Ok(Some(key));
    }
    // Import the legacy environment-based setup once; subsequent reads use the OS store.
    match std::env::var("GEMINI_API")
        .ok()
        .filter(|key| !key.trim().is_empty())
    {
        Some(key) => {
            set(GEMINI, &key)?;
            Ok(Some(key))
        }
        None => Ok(None),
    }
}

pub fn clef() -> Result<Option<String>, ()> {
    if let Some(key) = get(CLEF)? {
        return Ok(Some(key));
    }
    match std::env::var("CLEF_API")
        .ok()
        .filter(|key| !key.trim().is_empty())
    {
        Some(key) => {
            set(CLEF, &key)?;
            Ok(Some(key))
        }
        None => Ok(None),
    }
}

#[cfg(test)]
static VALUES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);
#[cfg(test)]
pub fn get(account: &str) -> Result<Option<String>, ()> {
    Ok(VALUES.lock().unwrap().get(account).cloned())
}
#[cfg(test)]
pub fn set(account: &str, value: &str) -> Result<(), ()> {
    VALUES.lock().unwrap().insert(account.into(), value.into());
    Ok(())
}
