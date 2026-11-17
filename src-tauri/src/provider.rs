//! Selected-Provider policy shared by saved settings, readiness and Evaluation.
//! No fallback: an invalid or unavailable selection never changes recipient.

use crate::setup::Diagnostic;
use std::time::Duration;

pub const DECISION_PROVIDER_JEV: &str = "jev";
pub const DECISION_ENDPOINT_JEV: &str = "https://api.typesafe.ai/v1/systemone";
pub const DECISION_PROVIDER_GEMINI: &str = "gemini";
pub const DECISION_ENDPOINT_GEMINI: &str =
    "https://generativelanguage.googleapis.com/v1beta/decisions";
pub const DECISION_MODEL_GEMINI: &str = "gemini-decision-1";
pub const DECISION_PROVIDER_CLEF: &str = "clef-flash";
pub const DECISION_ENDPOINT_CLEF: &str =
    "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-flash";
pub const DECISION_PROVIDER_CLEF_OMNI: &str = "clef-omni";
pub const DECISION_ENDPOINT_CLEF_OMNI: &str =
    "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/run/@cf/cloudflare/clef-omni";
pub const DECISION_PROVIDER_LAYA: &str = "laya";
pub const DECISION_ENDPOINT_LAYA: &str = "https://api.laya.community/v1/systemone";
pub const DECISION_PROVIDER_LOCAL: &str = "local";
pub const DECISION_ENDPOINT_LOCAL: &str = "http://127.0.0.1:8080/v1/systemone";

pub(crate) fn default_decision_provider() -> String {
    DECISION_PROVIDER_GEMINI.into()
}
pub(crate) fn default_decision_endpoint() -> String {
    DECISION_ENDPOINT_GEMINI.into()
}

fn default_endpoint(provider: &str) -> &'static str {
    match provider {
        DECISION_PROVIDER_GEMINI => DECISION_ENDPOINT_GEMINI,
        DECISION_PROVIDER_JEV => DECISION_ENDPOINT_JEV,
        DECISION_PROVIDER_CLEF => DECISION_ENDPOINT_CLEF,
        DECISION_PROVIDER_CLEF_OMNI => DECISION_ENDPOINT_CLEF_OMNI,
        DECISION_PROVIDER_LAYA => DECISION_ENDPOINT_LAYA,
        DECISION_PROVIDER_LOCAL => DECISION_ENDPOINT_LOCAL,
        // A custom Provider must name its recipient, not inherit Jev's.
        _ => "",
    }
}

pub(crate) const COMMUNITY_CONSENT_MESSAGE: &str = "Accept the community stored-data warning in Settings for this exact endpoint before checking or evaluating.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transport {
    pub provider: String,
    pub endpoint: String,
    pub community_consent_endpoint: Option<String>,
}

pub(crate) struct PolicyError {
    pub code: &'static str,
    pub message: &'static str,
}

impl PolicyError {
    pub(crate) fn diagnostic(&self, provider: &str) -> Diagnostic {
        Diagnostic {
            id: provider_id(provider),
            status: match self.code {
                "missing_key" => "missing",
                "unavailable" => "unavailable",
                _ => "invalid",
            },
            message: self.message,
        }
    }
}

pub(crate) struct Prepared {
    pub transport: Transport,
    pub key: String,
    pub client: reqwest::Client,
}

impl Transport {
    pub fn jev() -> Self {
        Self {
            provider: default_decision_provider(),
            endpoint: default_decision_endpoint(),
            community_consent_endpoint: None,
        }
    }

    pub fn from_config(config: &crate::setup::Config) -> Self {
        Self {
            provider: config.decision_provider.clone(),
            endpoint: config.decision_endpoint.clone(),
            community_consent_endpoint: config.community_consent_endpoint.clone(),
        }
        .resolved()
    }

    fn resolved(&self) -> Self {
        let provider = if self.provider.trim().is_empty() {
            default_decision_provider()
        } else {
            self.provider.clone()
        };
        let endpoint = if self.endpoint.trim().is_empty()
            || (provider == DECISION_PROVIDER_LOCAL && self.endpoint == "local")
        {
            default_endpoint(&provider).into()
        } else {
            self.endpoint.clone()
        };
        Self {
            provider,
            endpoint,
            community_consent_endpoint: self.community_consent_endpoint.clone(),
        }
    }

    /// Recheck even for direct native calls that bypass saved configuration.
    pub(crate) fn validated(&self) -> Result<Self, PolicyError> {
        let selected = self.resolved();
        if selected.provider.len() > 64
            || !selected
                .provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(PolicyError { code: "invalid_request", message: "Choose a valid decision-engine provider (letters, digits, underscores, hyphens)." });
        }
        if selected.provider == DECISION_PROVIDER_LOCAL && !is_local_endpoint(&selected.endpoint) {
            return Err(PolicyError { code: "invalid_request", message: "The local sidecar endpoint must stay on this device: use a localhost URL (127.0.0.1, ::1, localhost) or \"local\"." });
        }
        if !is_safe_decision_endpoint(&selected.endpoint) {
            return Err(PolicyError { code: "invalid_request", message: "Use HTTPS for remote decision-engine endpoints; HTTP is allowed only on localhost (127.0.0.1, ::1, localhost). Keep credentials in the OS store, not URL user information or credential query/fragment fields." });
        }
        if !community_consent_valid(
            &selected.provider,
            &selected.endpoint,
            selected.community_consent_endpoint.as_deref(),
        ) {
            return Err(PolicyError {
                code: "community_consent_required",
                message: COMMUNITY_CONSENT_MESSAGE,
            });
        }
        Ok(selected)
    }

    /// Resolve and revalidate before either readiness or execution can send.
    /// The existing fake adapter skips external account/credential setup only.
    pub(crate) fn prepare(&self, fake: bool) -> Result<Prepared, PolicyError> {
        let transport = self.validated()?;
        let key = if fake {
            String::new()
        } else {
            if account_setup_required(&transport.endpoint) {
                return Err(PolicyError { code: "provider_setup_required", message: "Replace ACCOUNT_ID in the Cloudflare endpoint with your account ID and save its API token in Settings before checking or evaluating." });
            }
            resolve_key(&transport.provider)?
        };
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none());
        if is_local_endpoint(&transport.endpoint) {
            // Never use environment proxies or external DNS for loopback.
            builder = builder
                .no_proxy()
                .resolve("localhost", "127.0.0.1:0".parse().unwrap());
        }
        let client = builder.build().map_err(|_| PolicyError { code: "unavailable",
            message: "The bounded decision-engine transport could not be prepared. Check local resources and retry." })?;
        Ok(Prepared {
            transport,
            key,
            client,
        })
    }
}

fn account_setup_required(endpoint: &str) -> bool {
    url::Url::parse(endpoint).is_ok_and(|url| {
        url.host_str()
            .is_some_and(|host| host.trim_end_matches('.') == "api.cloudflare.com")
            && url
                .path()
                .split('/')
                .any(|part| part.eq_ignore_ascii_case("ACCOUNT_ID"))
    })
}

pub(crate) fn credential_account(provider: &str) -> Option<&'static str> {
    match provider {
        DECISION_PROVIDER_GEMINI => Some(crate::secrets::GEMINI),
        DECISION_PROVIDER_JEV => Some(crate::secrets::JEV),
        DECISION_PROVIDER_CLEF | DECISION_PROVIDER_CLEF_OMNI => Some(crate::secrets::CLEF),
        _ => None,
    }
}

fn resolve_key(provider: &str) -> Result<String, PolicyError> {
    let result = match credential_account(provider) {
        Some(crate::secrets::GEMINI) => crate::secrets::gemini(),
        Some(crate::secrets::JEV) => crate::secrets::jev(),
        Some(crate::secrets::CLEF) => crate::secrets::clef(),
        // Community, local and custom endpoints carry no managed secret.
        _ => return Ok(String::new()),
    };
    result
        .map_err(|_| credential_error(provider, "unavailable"))?
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| credential_error(provider, "missing_key"))
}

fn credential_error(provider: &str, code: &'static str) -> PolicyError {
    let message = match (provider, code) {
        (DECISION_PROVIDER_GEMINI, "missing_key") => "Enter your Gemini API key in setup. Create one in Google AI Studio; it is saved in the OS credential manager, never in config.json.",
        (DECISION_PROVIDER_GEMINI, _) => "Unlock the OS credential manager and retry the Gemini check.",
        (DECISION_PROVIDER_JEV, "missing_key") => "Enter your Jev API key in setup. It is saved in the OS credential manager; OpenCode is optional for documents.",
        (DECISION_PROVIDER_CLEF_OMNI, "missing_key") => "Enter your clef-omni key in setup (same Cloudflare API token as clef-flash). It is saved in the OS credential manager; the free tier needs no card.",
        (_, "missing_key") => "Enter your clef-flash key in setup. It is saved in the OS credential manager; the free tier needs no card.",
        (DECISION_PROVIDER_JEV, _) => "Unlock the OS credential manager and retry the Jev check.",
        (DECISION_PROVIDER_CLEF_OMNI, _) => "Unlock the OS credential manager and retry the clef-omni check.",
        (DECISION_PROVIDER_CLEF, _) => "Unlock the OS credential manager and retry the clef-flash check.",
        _ => "The bounded decision-engine transport could not be prepared. Check local resources and retry.",
    };
    PolicyError { code, message }
}

pub(crate) fn save_key(provider: &str, key: &str) -> Diagnostic {
    let id = provider_id(provider);
    let Some(account) = credential_account(provider) else {
        return if provider == DECISION_PROVIDER_LAYA {
            Diagnostic { id, status: "invalid", message: "The community endpoint needs no key; leave the key blank. Requests may be stored and are rate-limited per IP." }
        } else {
            Diagnostic {
                id,
                status: "invalid",
                message: "Choose a supported decision-engine Provider before saving its key.",
            }
        };
    };
    if key.trim().is_empty()
        || key.encode_utf16().count() > 1280
        || key.chars().any(char::is_control)
    {
        return Diagnostic { id, status: "invalid", message: "Enter a nonempty decision-engine key without control characters (at most 1280 UTF-16 units, the Windows credential limit)." };
    }
    match crate::secrets::set(account, key) {
        Ok(()) => Diagnostic {
            id,
            status: "ready",
            message: "Decision-engine key saved in the OS credential manager.",
        },
        Err(()) => Diagnostic {
            id,
            status: "unavailable",
            message: "Unlock the OS credential manager and retry. The key was not saved to disk.",
        },
    }
}

pub(crate) fn provider_id(provider: &str) -> &'static str {
    let provider = if provider.trim().is_empty() {
        DECISION_PROVIDER_JEV
    } else {
        provider
    };
    match provider {
        DECISION_PROVIDER_GEMINI => "gemini",
        DECISION_PROVIDER_JEV => "jev",
        DECISION_PROVIDER_CLEF => "clef-flash",
        DECISION_PROVIDER_CLEF_OMNI => "clef-omni",
        DECISION_PROVIDER_LAYA => "laya",
        DECISION_PROVIDER_LOCAL => "local",
        _ => "decision-engine",
    }
}

#[cfg(test)]
pub(crate) fn native_cloudflare_model(provider: &str) -> Option<&'static str> {
    match provider {
        DECISION_PROVIDER_CLEF => Some("clef-flash"),
        DECISION_PROVIDER_CLEF_OMNI => Some("clef-omni"),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Wire {
    SystemOne,
    Cloudflare(&'static str),
    Gemini,
}

/// Selected wire envelope. Gemini selects its own envelope by Provider because
/// its endpoint has no account-specific placeholder; the native Workers AI route
/// selects by path; compatible custom endpoints keep the System One contract.
pub(crate) fn wire(provider: &str, endpoint: &str) -> Wire {
    if provider == DECISION_PROVIDER_GEMINI {
        Wire::Gemini
    } else if let Some(model) = wire_model(endpoint) {
        Wire::Cloudflare(model)
    } else {
        Wire::SystemOne
    }
}

pub(crate) fn wire_model(endpoint: &str) -> Option<&'static str> {
    url::Url::parse(endpoint).ok().and_then(|url| {
        ["clef-flash", "clef-omni"].into_iter().find(|model| {
            url.path()
                .ends_with(&format!("/ai/run/@cf/cloudflare/{model}"))
        })
    })
}

pub(crate) fn contains_credential(bytes: &[u8], key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    if bytes.windows(key.len()).any(|part| part == key.as_bytes()) {
        return true;
    }
    // Inspect string tokens even when the surrounding JSON is malformed. A
    // missing brace must not make an escaped credential safe to retain.
    let mut position = 0;
    while let Some(offset) = bytes[position..].iter().position(|byte| *byte == b'"') {
        let start = position + offset;
        let mut end = start + 1;
        while end < bytes.len() && bytes[end] != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        let decoded = if end < bytes.len() {
            serde_json::from_slice::<String>(&bytes[start..=end])
        } else {
            let mut token = bytes[start..].to_vec();
            token.push(b'"');
            serde_json::from_slice::<String>(&token)
        };
        // Withhold undecodable quoted content rather than risk a secret echo.
        if decoded.map_or(true, |value| value.contains(key)) {
            return true;
        }
        position = (end + 1).min(bytes.len());
    }
    false
}

/// Keep normal raw diagnostics byte-identical; never retain an echoed secret,
/// including JSON-escaped values. Withhold that body rather than rewrite it.
pub(crate) fn redacted_response(bytes: Vec<u8>, key: &str) -> Vec<u8> {
    if contains_credential(&bytes, key) {
        b"Provider response withheld: credential echo.".to_vec()
    } else {
        bytes
    }
}

pub(crate) fn readiness_result(provider: &str, result: Result<(), &'static str>) -> Diagnostic {
    let id = provider_id(provider);
    match (provider, result) {
        (DECISION_PROVIDER_GEMINI, Ok(())) => Diagnostic { id, status: "ready", message: "Gemini Decision 1 authenticated successfully. Hosted: selected career text and retrieved saved statements leave the device to Google; the no-cost API tier is for prototyping." },
        (DECISION_PROVIDER_JEV, Ok(())) => Diagnostic { id, status: "ready", message: "Jev authenticated successfully. Evaluation sends selected career text to TypeSafe; OpenCode is needed only if you choose it as the document generator." },
        (DECISION_PROVIDER_LAYA, Ok(())) => Diagnostic { id, status: "ready", message: "laya community endpoint answered the connection check. Community endpoint: selected career text and retrieved saved statements leave the device; requests may be stored and are rate-limited per IP." },
        (DECISION_PROVIDER_LOCAL, Ok(())) => Diagnostic { id, status: "ready", message: "Local sidecar is ready. Career Materials stay on this device; no career text leaves the machine." },
        (DECISION_PROVIDER_CLEF_OMNI, Ok(())) => Diagnostic { id, status: "ready", message: "clef-omni authenticated successfully. Free-tier hosted: selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets." },
        (DECISION_PROVIDER_CLEF, Ok(())) => Diagnostic { id, status: "ready", message: "clef-flash authenticated successfully. Free-tier hosted: selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets." },
        (_, Ok(())) => Diagnostic { id, status: "ready", message: "The configured decision engine answered the connection check. Evaluation sends selected career text to this recipient." },
        (DECISION_PROVIDER_GEMINI, Err("invalid_key")) => Diagnostic { id, status: "invalid", message: "Gemini rejected the saved key. Replace it in setup; the key and server response are withheld." },
        (DECISION_PROVIDER_JEV, Err("invalid_key")) => Diagnostic { id, status: "invalid", message: "Jev rejected the saved key. Replace it in setup; the key and server response are withheld." },
        (DECISION_PROVIDER_LAYA, Err("invalid_key")) => Diagnostic { id, status: "invalid", message: "laya community endpoint rejected the connection check. Verify the community endpoint URL; requests are rate-limited per IP." },
        (DECISION_PROVIDER_CLEF_OMNI, Err("invalid_key")) => Diagnostic { id, status: "invalid", message: "clef-omni rejected the saved key. Replace it in setup; the key and server response are withheld." },
        (DECISION_PROVIDER_CLEF, Err("invalid_key")) => Diagnostic { id, status: "invalid", message: "clef-flash rejected the saved key. Replace it in setup; the key and server response are withheld." },
        (_, Err("invalid_key")) => Diagnostic { id, status: "invalid", message: "The configured decision engine rejected the connection check. Verify its endpoint; server details are withheld." },
        (DECISION_PROVIDER_GEMINI, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "Gemini returned an incompatible structured contract. Check the supported Decisions API contract before retrying." },
        (DECISION_PROVIDER_JEV, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "Jev returned an incompatible structured contract. Check the supported API contract before retrying." },
        (DECISION_PROVIDER_LAYA, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "laya returned an incompatible structured contract. Check the supported API contract before retrying." },
        (DECISION_PROVIDER_LOCAL, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "The local sidecar returned an incompatible structured contract. Use a sidecar exposing the SystemOne shape before retrying." },
        (DECISION_PROVIDER_CLEF_OMNI, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "clef-omni returned an incompatible structured contract. Check the supported API contract before retrying." },
        (DECISION_PROVIDER_CLEF, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "clef-flash returned an incompatible structured contract. Check the supported API contract before retrying." },
        (_, Err("invalid_request" | "malformed_output" | "incomplete_output")) => Diagnostic { id, status: "invalid", message: "The configured decision engine returned an incompatible structured contract. Check the supported API contract before retrying." },
        (DECISION_PROVIDER_CLEF | DECISION_PROVIDER_CLEF_OMNI, Err("quota_exhausted")) => Diagnostic { id, status: "unavailable", message: "clef daily free allocation is spent (10,000 Neurons/day). Retry after the daily reset at 00:00 UTC; jobFinder will recheck automatically while the window is visible. Or switch Provider: Evaluations stay retryable with frozen inputs." },
        (DECISION_PROVIDER_GEMINI, Err("quota_exhausted")) => Diagnostic { id, status: "unavailable", message: "Gemini's daily request allowance for this key's project is spent. Retry after the daily reset at midnight Pacific time; jobFinder rechecks automatically while the window is visible. Or switch Provider: Evaluations stay retryable with frozen inputs." },
        (DECISION_PROVIDER_JEV, Err("payment_required")) => Diagnostic { id, status: "unavailable", message: "TypeSafe requires payment or available API credits (HTTP 402). Check billing/credits for the saved key's account, or switch the decision-engine Provider to the free-tier hosted option in Settings — frozen posting and snapshots are preserved for retry. jobFinder will recheck automatically while the window is visible." },
        (_, Err("payment_required")) => Diagnostic { id, status: "unavailable", message: "The decision engine reported payment required (HTTP 402). Check billing/credits for the saved key's account, or switch the decision-engine Provider in Settings — frozen posting and snapshots are preserved for retry. jobFinder will recheck automatically while the window is visible." },
        (DECISION_PROVIDER_GEMINI, Err(_)) => Diagnostic { id, status: "unavailable", message: "Gemini Decision 1 is unavailable or its bounded check failed. Check connectivity; jobFinder rechecks automatically while the window is visible." },
        (DECISION_PROVIDER_JEV, Err(_)) => Diagnostic { id, status: "unavailable", message: "Jev is unavailable or its bounded check failed. Check connectivity and retry after rate limits or service recovery." },
        (DECISION_PROVIDER_LAYA, Err(_)) => Diagnostic { id, status: "unavailable", message: "laya is unavailable or its bounded check failed. Check connectivity; community requests are rate-limited per IP and jobFinder will recheck automatically while the window is visible." },
        (DECISION_PROVIDER_LOCAL, Err(_)) => Diagnostic { id, status: "unavailable", message: "The local sidecar is unavailable. Start llama-server with Julia-1 using the download and launch instructions in Settings, and keep it running. Expected default endpoint: http://127.0.0.1:8080/v1/systemone; if you changed the port, verify the saved localhost endpoint. Select Check saved settings after startup; Evaluation start stays blocked until readiness recovers. jobFinder rechecks automatically while the window is visible." },
        (DECISION_PROVIDER_CLEF_OMNI, Err(_)) => Diagnostic { id, status: "unavailable", message: "clef-omni is unavailable or its bounded check failed. Check connectivity; jobFinder will recheck automatically while the window is visible." },
        (DECISION_PROVIDER_CLEF, Err(_)) => Diagnostic { id, status: "unavailable", message: "clef-flash is unavailable or its bounded check failed. Check connectivity; jobFinder will recheck automatically while the window is visible." },
        (_, Err(_)) => Diagnostic { id, status: "unavailable", message: "The configured decision engine is unavailable or its bounded check failed. Check connectivity and retry; switching Provider is manual." },
    }
}

fn community_consent_valid(provider: &str, endpoint: &str, consent: Option<&str>) -> bool {
    let community_recipient = url::Url::parse(endpoint).is_ok_and(|url| {
        url.host_str()
            .is_some_and(|host| host.trim_end_matches('.') == "api.laya.community")
    });
    (provider != DECISION_PROVIDER_LAYA && !community_recipient)
        || (!endpoint.trim().is_empty() && consent == Some(endpoint))
}

pub(crate) fn is_local_endpoint(endpoint: &str) -> bool {
    endpoint.len() <= 2048
        && url::Url::parse(endpoint).is_ok_and(|parsed| {
            matches!(parsed.scheme(), "http" | "https")
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.host_str().is_some_and(|host| {
                    matches!(
                        host.trim_start_matches('[').trim_end_matches(']'),
                        "127.0.0.1" | "::1" | "localhost"
                    )
                })
        })
}

fn credential_fields(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        url::form_urlencoded::parse(value.as_bytes()).any(|(name, _)| {
            matches!(
                name.to_ascii_lowercase().replace(['-', '_'], "").as_str(),
                "key"
                    | "apikey"
                    | "token"
                    | "apitoken"
                    | "accesstoken"
                    | "refreshtoken"
                    | "authtoken"
                    | "bearertoken"
                    | "auth"
                    | "authorization"
                    | "password"
                    | "passwd"
                    | "pwd"
                    | "secret"
                    | "apisecret"
                    | "clientsecret"
                    | "credential"
                    | "credentials"
                    | "sig"
                    | "signature"
            )
        })
    })
}

pub(crate) fn is_safe_decision_endpoint(endpoint: &str) -> bool {
    endpoint.len() <= 2048
        && url::Url::parse(endpoint).is_ok_and(|parsed| {
            parsed.host_str().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && !credential_fields(parsed.query())
                && !credential_fields(parsed.fragment())
                && (parsed.scheme() == "https"
                    || (parsed.scheme() == "http" && is_local_endpoint(endpoint)))
        })
}

/// Privacy line shown before a Provider is picked and alongside its Runs.
#[allow(dead_code)]
pub fn provider_privacy(provider: &str) -> &'static str {
    match provider {
        DECISION_PROVIDER_GEMINI => "Gemini hosted: selected career text and retrieved saved statements leave the device to Google; the no-cost API tier is for prototyping.",
        DECISION_PROVIDER_JEV => "Jev hosted: selected career text and retrieved saved statements leave the device to TypeSafe; OpenCode is needed only if you choose it as the document generator.",
        DECISION_PROVIDER_CLEF | DECISION_PROVIDER_CLEF_OMNI => "Free-tier hosted: selected career text and retrieved saved statements leave the device to the hosted Provider; no card required, daily allocation resets.",
        DECISION_PROVIDER_LAYA => "Community endpoint: selected career text and retrieved saved statements leave the device to the community Provider, rate-limited per IP; requests may be stored. Avoid sensitive Career Materials.",
        DECISION_PROVIDER_LOCAL => "Local-only: Career Materials stay on this device; no career text leaves the machine.",
        _ => "Hosted: selected career text and retrieved saved statements leave the device to the configured Provider.",
    }
}
