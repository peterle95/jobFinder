//! A short company description from a public company website (plan step 13).
//!
//! The user names the site (a link from the posting or a typed address) and
//! starts the request with a button. Nothing here runs on its own, nothing is
//! cached, and the request carries nothing from Career Materials or the
//! posting. Four layers keep the policy testable without a network:
//! candidates from the posting, the URL policy, the address policy and the
//! pinned transport. What comes back is untrusted: it only becomes a
//! suggestion the user edits, and the same validators as typed input apply.

use crate::{company, storage::StorageError};
use html5gum::{DefaultEmitter, StartTag, Token, Tokenizer};
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_TYPE, LOCATION, USER_AGENT};
use serde::Serialize;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::sync::watch;
use url::{Host, Url};

const URL_MAX: usize = 2048;
const REDIRECT_MAX: usize = 3;
const BODY_MAX: usize = 1024 * 1024;
const DESCRIPTION_MIN: usize = 20;
const DESCRIPTION_MAX: usize = 500;
const CANDIDATE_MAX: usize = 3;
const CLIENT_NAME: &str = concat!("jobFinder/", env!("CARGO_PKG_VERSION"));

/// Hosts under these suffixes are never fetched.
const REFUSED_SUFFIXES: &[&str] = &[
    ".localhost",
    ".local",
    ".internal",
    ".lan",
    ".home.arpa",
    ".test",
    ".invalid",
    ".example",
];

/// One of these leading labels is removed from a posting link's host.
const STRIPPED_LABELS: &[&str] = &[
    "www", "careers", "career", "jobs", "job", "karriere", "apply",
];

/// Job boards, applicant-tracking systems, social networks and link
/// shorteners. An entry with a dot matches that host and its subdomains; an
/// entry without one matches any label of the host.
const EXCLUDED_HOSTS: &[&str] = &[
    "linkedin",
    "indeed",
    "glassdoor",
    "xing",
    "stepstone",
    "monster",
    "kununu",
    "greenhouse.io",
    "lever.co",
    "myworkdayjobs.com",
    "smartrecruiters.com",
    "personio",
    "join.com",
    "ashbyhq.com",
    "bamboohr.com",
    "recruitee.com",
    "teamtailor.com",
    "workable.com",
    "google",
    "facebook",
    "instagram",
    "twitter",
    "x.com",
    "youtube",
    "bit.ly",
    "t.co",
];

/// A same-host link with one of these path prefixes is the second page read
/// when the first has no description.
const ABOUT_PATHS: &[&str] = &["/about", "/company", "/ueber-uns", "/uber-uns"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Invalid,
    Refused,
    Unreachable,
    Unavailable,
    Empty,
    Cancelled,
}

/// Fixed strings only: no response body, header or address reaches an error.
impl From<Failure> for StorageError {
    fn from(failure: Failure) -> Self {
        let (code, message) = match failure {
            Failure::Invalid => (
                "company_url_invalid",
                "Enter a public https address such as https://example.com.",
            ),
            Failure::Refused => (
                "company_url_refused",
                "jobFinder only fetches public websites over HTTPS. Type the company description instead.",
            ),
            Failure::Unreachable => (
                "company_site_unreachable",
                "The company website could not be reached. Type the company description instead.",
            ),
            Failure::Unavailable => (
                "company_site_unavailable",
                "The company website did not return a page jobFinder can read. Type the company description instead.",
            ),
            Failure::Empty => (
                "company_site_empty",
                "The page did not contain a company description. Type one instead.",
            ),
            Failure::Cancelled => ("cancelled", "The website lookup was cancelled."),
        };
        StorageError { code, message }
    }
}

/// A suggestion for the company fields. The user edits it before use.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Found {
    pub name: Option<String>,
    /// Completes "{name} ..."; `None` when the step-7 rules do not apply.
    pub focus: Option<String>,
    pub source_text: String,
    pub source_url: String,
}

enum Resolver {
    System,
    #[cfg(test)]
    Stub(Vec<(String, Vec<IpAddr>)>),
}

/// Limits and resolution for one lookup. Production code only ever uses
/// [`Policy::production`]; the fixture fields exist only in test builds.
pub(crate) struct Policy {
    connect_timeout: Duration,
    request_timeout: Duration,
    deadline: Duration,
    resolver: Resolver,
    /// A named host mapped to a local fixture, exempt from the URL and
    /// address policy so plain HTTP on a chosen port can be served.
    #[cfg(test)]
    fixture: Option<(String, SocketAddr)>,
    /// Port given to pinned addresses, so a guard test can point a would-be
    /// connection at a local listener. 0 means the scheme's port.
    #[cfg(test)]
    pinned_port: u16,
}

pub(crate) fn validate_url(input: &str) -> Result<Url, Failure> {
    Policy::production().validate(input)
}

impl Policy {
    pub(crate) fn production() -> Self {
        Policy {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(10),
            deadline: Duration::from_secs(20),
            resolver: Resolver::System,
            #[cfg(test)]
            fixture: None,
            #[cfg(test)]
            pinned_port: 0,
        }
    }

    /// Layer 2 for user input: a bare host gets `https://`, then [`Self::check`].
    fn validate(&self, input: &str) -> Result<Url, Failure> {
        let input = input.trim();
        if input.is_empty() || input.len() > URL_MAX {
            return Err(Failure::Invalid);
        }
        let url = if input.contains("://") {
            Url::parse(input)
        } else {
            Url::parse(&format!("https://{input}"))
        }
        .map_err(|_| Failure::Invalid)?;
        self.check(url)
    }

    /// Layer 2: https on port 443, no user information, a public-looking DNS
    /// name; query and fragment removed. `http` is upgraded to `https`.
    fn check(&self, mut url: Url) -> Result<Url, Failure> {
        url.set_query(None);
        url.set_fragment(None);
        #[cfg(test)]
        if self.is_fixture(&url) {
            return Ok(url);
        }
        if url.scheme() == "http" {
            url.set_scheme("https").map_err(|_| Failure::Refused)?;
        }
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some_and(|port| port != 443)
        {
            return Err(Failure::Refused);
        }
        let Some(Host::Domain(domain)) = url.host() else {
            return Err(Failure::Refused);
        };
        let domain = domain.strip_suffix('.').unwrap_or(domain).to_owned();
        if !domain.contains('.')
            || domain.split('.').any(str::is_empty)
            || REFUSED_SUFFIXES
                .iter()
                .any(|suffix| domain.ends_with(suffix))
        {
            return Err(Failure::Refused);
        }
        url.set_host(Some(&domain)).map_err(|_| Failure::Refused)?;
        if url.as_str().len() > URL_MAX {
            return Err(Failure::Invalid);
        }
        Ok(url)
    }

    /// A `Location` from the current page, counted against the redirect
    /// limit and checked like the first address.
    fn redirect(
        &self,
        current: &Url,
        location: &str,
        redirects: &mut usize,
    ) -> Result<Url, Failure> {
        if *redirects >= REDIRECT_MAX {
            return Err(Failure::Unavailable);
        }
        *redirects += 1;
        let next = current.join(location).map_err(|_| Failure::Unavailable)?;
        self.check(next)
    }

    /// Layer 3 applied to every address the host resolves to, once. The
    /// returned addresses are the only ones the connection may use.
    async fn resolve(&self, url: &Url) -> Result<Vec<SocketAddr>, Failure> {
        let host = url.host_str().ok_or(Failure::Refused)?;
        #[cfg(test)]
        if let Some((name, address)) = &self.fixture {
            if name == host {
                return Ok(vec![*address]);
            }
        }
        let addresses: Vec<IpAddr> = match &self.resolver {
            Resolver::System => tokio::net::lookup_host((host, 443))
                .await
                .map_err(|_| Failure::Unreachable)?
                .map(|address| address.ip())
                .collect(),
            #[cfg(test)]
            Resolver::Stub(table) => table
                .iter()
                .find(|(name, _)| name == host)
                .map(|(_, addresses)| addresses.clone())
                .ok_or(Failure::Unreachable)?,
        };
        if addresses.is_empty() {
            return Err(Failure::Unreachable);
        }
        if !addresses.iter().all(|address| is_public(*address)) {
            return Err(Failure::Refused);
        }
        Ok(addresses
            .into_iter()
            .map(|address| SocketAddr::new(address, self.pinned_port()))
            .collect())
    }

    #[cfg(test)]
    fn is_fixture(&self, url: &Url) -> bool {
        self.fixture
            .as_ref()
            .is_some_and(|(name, _)| url.host_str() == Some(name.as_str()))
    }

    fn pinned_port(&self) -> u16 {
        #[cfg(test)]
        return self.pinned_port;
        #[cfg(not(test))]
        0
    }

    /// A client for one hop. It can only connect to `addresses`, ignores
    /// system proxies, follows no redirects and keeps no cookies.
    fn client(&self, host: &str, addresses: &[SocketAddr]) -> Result<reqwest::Client, Failure> {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(self.connect_timeout)
            .timeout(self.request_timeout)
            .resolve_to_addrs(host, addresses)
            .build()
            .map_err(|_| Failure::Unreachable)
    }

    /// Layer 4: one HTML page, following at most the remaining redirects.
    async fn page(&self, mut url: Url, redirects: &mut usize) -> Result<(String, Url), Failure> {
        loop {
            let addresses = self.resolve(&url).await?;
            let host = url.host_str().ok_or(Failure::Refused)?.to_owned();
            let mut response = self
                .client(&host, &addresses)?
                .get(url.clone())
                .header(USER_AGENT, CLIENT_NAME)
                .header(ACCEPT, "text/html")
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await
                .map_err(|_| Failure::Unreachable)?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or(Failure::Unavailable)?
                    .to_owned();
                url = self.redirect(&url, &location, redirects)?;
                continue;
            }
            if status != 200 || !is_html(response.headers().get(CONTENT_TYPE)) {
                return Err(Failure::Unavailable);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Unreachable)? {
                let room = BODY_MAX - body.len();
                body.extend_from_slice(&chunk[..chunk.len().min(room)]);
                if body.len() == BODY_MAX {
                    break;
                }
            }
            return Ok((String::from_utf8_lossy(&body).into_owned(), url));
        }
    }

    /// At most two pages: the named one and, without a description there,
    /// its about page.
    async fn lookup(&self, url: Url) -> Result<Found, Failure> {
        let mut redirects = 0;
        let (html, mut source) = self.page(url, &mut redirects).await?;
        let mut extracted = extract(&html, &source);
        if let Some(about) = extracted.about_link.take().map(|link| self.check(link)) {
            // An about link failing the URL policy, or an about page that
            // fails, leaves the result to the first page.
            if let Ok((html, about_page)) = match about {
                Ok(about) => self.page(about, &mut redirects).await,
                Err(failure) => Err(failure),
            } {
                let more = extract(&html, &about_page);
                if more.description.is_some() {
                    extracted.description = more.description;
                    extracted.name = extracted.name.or(more.name);
                    source = about_page;
                }
            }
        }
        found(extracted, &source)
    }
}

/// The whole action under the 20 s deadline.
pub(crate) async fn fetch(policy: &Policy, input: &str) -> Result<Found, Failure> {
    let url = policy.validate(input)?;
    tokio::time::timeout(policy.deadline, policy.lookup(url))
        .await
        .map_err(|_| Failure::Unreachable)?
}

/// [`fetch`] raced against the operation's cancellation.
pub(crate) async fn fetch_until_cancelled(
    policy: &Policy,
    input: &str,
    mut cancellation: watch::Receiver<bool>,
) -> Result<Found, Failure> {
    tokio::select! {
        biased;
        _ = cancelled(&mut cancellation) => Err(Failure::Cancelled),
        result = fetch(policy, input) => result,
    }
}

async fn cancelled(cancellation: &mut watch::Receiver<bool>) {
    while !*cancellation.borrow_and_update() {
        if cancellation.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn is_html(content_type: Option<&reqwest::header::HeaderValue>) -> bool {
    content_type
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .is_some_and(|value| value == "text/html" || value == "application/xhtml+xml")
}

/// Layer 3: only globally routable unicast addresses.
pub(crate) fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => public_v4(address),
        IpAddr::V6(address) => {
            if let Some(embedded) = address.to_ipv4_mapped() {
                return public_v4(embedded);
            }
            let segments = address.segments();
            if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return public_v4(nat64_embedded(address));
            }
            segments[0] & 0xe000 == 0x2000
                && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
                && segments[0] != 0x2002
                && !(segments[0] == 0x2001 && segments[1] < 0x0200)
        }
    }
}

fn nat64_embedded(address: Ipv6Addr) -> Ipv4Addr {
    let octets = address.octets();
    Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15])
}

fn public_v4(address: Ipv4Addr) -> bool {
    const REFUSED: &[([u8; 4], u32)] = &[
        ([0, 0, 0, 0], 8),
        ([10, 0, 0, 0], 8),
        ([100, 64, 0, 0], 10),
        ([127, 0, 0, 0], 8),
        ([169, 254, 0, 0], 16),
        ([172, 16, 0, 0], 12),
        ([192, 0, 0, 0], 24),
        ([192, 0, 2, 0], 24),
        ([192, 88, 99, 0], 24),
        ([192, 168, 0, 0], 16),
        ([198, 18, 0, 0], 15),
        ([198, 51, 100, 0], 24),
        ([203, 0, 113, 0], 24),
        ([224, 0, 0, 0], 4),
        ([240, 0, 0, 0], 4),
    ];
    let value = u32::from(address);
    !REFUSED.iter().any(|(network, prefix)| {
        let mask = u32::MAX << (32 - prefix);
        value & mask == u32::from(Ipv4Addr::from(*network))
    })
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Extracted {
    pub name: Option<String>,
    pub description: Option<String>,
    /// Set only when there is no description.
    pub about_link: Option<Url>,
}

#[derive(Clone, Copy, PartialEq)]
enum Capture {
    Title,
    JsonLd,
}

/// Reads only the JSON-LD organisation description, `og:description`,
/// `<meta name="description">`, `og:site_name`, `<title>` and links.
pub(crate) fn extract(html: &str, page: &Url) -> Extracted {
    let mut emitter = DefaultEmitter::default();
    // Script and title contents are text, not markup.
    emitter.naively_switch_states(true);
    let mut json_ld = None;
    let mut og_description = None;
    let mut meta_description = None;
    let mut site_name = None;
    let mut title = None;
    let mut about_link = None;
    let mut capture: Option<(Capture, String)> = None;
    for token in Tokenizer::new_with_emitter(html, emitter).flatten() {
        match token {
            Token::StartTag(tag) => match &tag.name[..] {
                b"title" if title.is_none() => capture = Some((Capture::Title, String::new())),
                b"script"
                    if attribute(&tag, "type").is_some_and(|kind| {
                        kind.trim().eq_ignore_ascii_case("application/ld+json")
                    }) =>
                {
                    capture = Some((Capture::JsonLd, String::new()))
                }
                b"meta" => {
                    let key = attribute(&tag, "property")
                        .or_else(|| attribute(&tag, "name"))
                        .map(|key| key.trim().to_ascii_lowercase());
                    let content = attribute(&tag, "content");
                    let slot = match key.as_deref() {
                        Some("og:description") => &mut og_description,
                        Some("description") => &mut meta_description,
                        Some("og:site_name") => &mut site_name,
                        _ => continue,
                    };
                    if slot.is_none() {
                        *slot = content;
                    }
                }
                b"a" if about_link.is_none() => {
                    about_link = attribute(&tag, "href")
                        .and_then(|href| page.join(href.trim()).ok())
                        .filter(|link| is_about_link(link, page));
                }
                _ => {}
            },
            Token::String(text) => {
                if let Some((_, buffer)) = &mut capture {
                    buffer.push_str(&String::from_utf8_lossy(&text));
                }
            }
            Token::EndTag(tag) => {
                let closes = match capture.as_ref().map(|(kind, _)| *kind) {
                    Some(Capture::Title) => &tag.name[..] == b"title",
                    Some(Capture::JsonLd) => &tag.name[..] == b"script",
                    None => false,
                };
                if closes {
                    match capture.take() {
                        Some((Capture::Title, text)) => title = Some(text),
                        Some((Capture::JsonLd, text)) if json_ld.is_none() => {
                            json_ld = serde_json::from_str::<Value>(&text)
                                .ok()
                                .and_then(|value| organisation_description(&value, 0));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let description = [json_ld, og_description, meta_description]
        .into_iter()
        .flatten()
        .find_map(|value| {
            clean(&value)
                .filter(|value| value.chars().count() >= DESCRIPTION_MIN)
                .map(|value| company::cap(&value, DESCRIPTION_MAX))
        });
    let name = site_name
        .as_deref()
        .and_then(clean)
        .or_else(|| title.as_deref().and_then(clean).and_then(title_name))
        .map(|name| company::cap(&name, company::NAME_MAX));
    Extracted {
        about_link: about_link.filter(|_| description.is_none()),
        name,
        description,
    }
}

fn attribute(tag: &StartTag<()>, name: &str) -> Option<String> {
    tag.attributes
        .get(name.as_bytes())
        .map(|value| String::from_utf8_lossy(&value.value).into_owned())
}

fn is_about_link(link: &Url, page: &Url) -> bool {
    let path = link.path().to_ascii_lowercase();
    link.host_str() == page.host_str()
        && link.path() != page.path()
        && ABOUT_PATHS.iter().any(|prefix| path.starts_with(prefix))
}

fn organisation_description(value: &Value, depth: usize) -> Option<String> {
    if depth > 8 {
        return None;
    }
    let organisation = |kind: &str| matches!(kind, "Organization" | "Corporation");
    match value {
        Value::Array(items) => items
            .iter()
            .find_map(|item| organisation_description(item, depth + 1)),
        Value::Object(object) => {
            let is_organisation = match object.get("@type") {
                Some(Value::String(kind)) => organisation(kind),
                Some(Value::Array(kinds)) => kinds
                    .iter()
                    .any(|kind| kind.as_str().is_some_and(organisation)),
                _ => false,
            };
            match object.get("description") {
                Some(Value::String(description))
                    if is_organisation
                        && clean(description)
                            .is_some_and(|value| value.chars().count() >= DESCRIPTION_MIN) =>
                {
                    Some(description.clone())
                }
                _ => object
                    .get("@graph")
                    .and_then(|graph| organisation_description(graph, depth + 1)),
            }
        }
        _ => None,
    }
}

/// Whitespace collapsed and control characters removed; a value with the
/// replacement character (undecodable bytes) counts as missing.
fn clean(value: &str) -> Option<String> {
    if value.contains('\u{FFFD}') {
        return None;
    }
    let cleaned = value
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|character| !character.is_control())
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!cleaned.is_empty()).then_some(cleaned)
}

/// "Acme Robotics | Home" names "Acme Robotics".
fn title_name(title: String) -> Option<String> {
    let end = [" | ", " - ", " – "]
        .iter()
        .filter_map(|separator| title.find(separator))
        .min()
        .unwrap_or(title.len());
    let name = title[..end].trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn found(extracted: Extracted, page: &Url) -> Result<Found, Failure> {
    let description = extracted.description.ok_or(Failure::Empty)?;
    let name = extracted
        .name
        .filter(|name| company::plain_value(name, company::NAME_MAX));
    let focus = company::website_focus(&description, name.as_deref());
    let source_url = if company::plain_value(page.as_str(), URL_MAX) {
        page.to_string()
    } else {
        format!("{}/", page.origin().ascii_serialization())
    };
    Ok(Found {
        name,
        focus,
        source_text: description,
        source_url,
    })
}

/// Layer 1: hosts of `http://`, `https://` and `www.` links in the posting,
/// in posting order, at most three. E-mail addresses are not links.
pub(crate) fn website_candidates(posting: &str) -> Vec<String> {
    // ASCII lowercasing keeps every byte offset valid in `posting`.
    let lower = posting.to_ascii_lowercase();
    let mut hosts: Vec<String> = Vec::new();
    let mut at = 0;
    while hosts.len() < CANDIDATE_MAX {
        let Some((start, prefix)) = ["https://", "http://", "www."]
            .iter()
            .filter_map(|prefix| lower[at..].find(prefix).map(|index| (at + index, *prefix)))
            .min_by_key(|(index, _)| *index)
        else {
            break;
        };
        let end = lower[start..]
            .find(|character: char| {
                character.is_whitespace() || "<>\"'()[]{}|\\^`".contains(character)
            })
            .map_or(lower.len(), |index| start + index);
        at = end.max(start + prefix.len());
        if prefix == "www."
            && lower[..start]
                .chars()
                .next_back()
                .is_some_and(|character| character.is_alphanumeric() || "@./:-".contains(character))
        {
            continue;
        }
        let link = lower[start..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if let Some(host) = candidate_host(link) {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
    }
    hosts
}

fn candidate_host(link: &str) -> Option<String> {
    let url = if link.starts_with("www.") {
        Url::parse(&format!("https://{link}"))
    } else {
        Url::parse(link)
    }
    .ok()?;
    let Some(Host::Domain(host)) = url.host() else {
        return None;
    };
    let mut host = host.strip_suffix('.').unwrap_or(host);
    if let Some((label, rest)) = host.split_once('.') {
        if STRIPPED_LABELS.contains(&label) && rest.contains('.') {
            host = rest;
        }
    }
    let excluded = EXCLUDED_HOSTS.iter().any(|entry| {
        if entry.contains('.') {
            host == *entry || host.ends_with(&format!(".{entry}"))
        } else {
            host.split('.').any(|label| label == *entry)
        }
    });
    (!excluded && validate_url(host).is_ok()).then(|| host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const FIXTURE_HOST: &str = "acme.example";

    fn page(url: &str) -> Url {
        Url::parse(url).unwrap()
    }

    impl Policy {
        fn for_fixture(address: SocketAddr, stub: Vec<(&str, Vec<IpAddr>)>) -> Self {
            Policy {
                connect_timeout: Duration::from_secs(2),
                request_timeout: Duration::from_millis(700),
                deadline: Duration::from_secs(5),
                fixture: Some((FIXTURE_HOST.into(), address)),
                pinned_port: address.port(),
                ..Policy::guarded(stub, address.port())
            }
        }

        /// The production rules with a stub resolver; pinned addresses use
        /// `port` so a broken guard would reach the local listener.
        fn guarded(stub: Vec<(&str, Vec<IpAddr>)>, port: u16) -> Self {
            Policy {
                resolver: Resolver::Stub(
                    stub.into_iter()
                        .map(|(name, addresses)| (name.to_owned(), addresses))
                        .collect(),
                ),
                pinned_port: port,
                ..Policy::production()
            }
        }
    }

    struct Route {
        path: &'static str,
        status: u16,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
        delay: Duration,
    }

    fn html(path: &'static str, body: impl Into<Vec<u8>>) -> Route {
        Route {
            path,
            status: 200,
            headers: vec![("Content-Type", "text/html; charset=utf-8".into())],
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    fn redirect(path: &'static str, status: u16, location: String) -> Route {
        Route {
            path,
            status,
            headers: vec![("Location", location)],
            body: Vec::new(),
            delay: Duration::ZERO,
        }
    }

    struct Fixture {
        address: SocketAddr,
        connections: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl Fixture {
        fn url(&self, path: &str) -> String {
            format!("http://{FIXTURE_HOST}:{}{path}", self.address.port())
        }

        fn connections(&self) -> usize {
            self.connections.load(Ordering::SeqCst)
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    async fn serve(routes: Vec<Route>) -> Fixture {
        serve_with(|_| routes).await
    }

    /// A local HTTP/1.1 server answering each path from `routes`, which may
    /// use the server's own fixture URLs; unknown paths get 404. It counts
    /// connections before reading anything.
    async fn serve_with(routes: impl FnOnce(&dyn Fn(&str) -> String) -> Vec<Route>) -> Fixture {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let own_url = |path: &str| format!("http://{FIXTURE_HOST}:{}{path}", address.port());
        let routes = Arc::new(routes(&own_url));
        let (counter, log) = (connections.clone(), requests.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                let (routes, log) = (routes.clone(), log.clone());
                tokio::spawn(async move {
                    let mut bytes = Vec::new();
                    let mut buffer = [0; 4096];
                    while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                        match socket.read(&mut buffer).await {
                            Ok(0) | Err(_) => return,
                            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
                        }
                    }
                    let request = String::from_utf8_lossy(&bytes).into_owned();
                    log.lock().unwrap().push(request.clone());
                    let path = request.split_whitespace().nth(1).unwrap_or("");
                    let missing = Route {
                        path: "",
                        status: 404,
                        headers: vec![("Content-Type", "text/html".into())],
                        body: Vec::new(),
                        delay: Duration::ZERO,
                    };
                    let route = routes
                        .iter()
                        .find(|route| route.path == path)
                        .unwrap_or(&missing);
                    tokio::time::sleep(route.delay).await;
                    let mut head = format!(
                        "HTTP/1.1 {} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n",
                        route.status,
                        route.body.len()
                    );
                    for (name, value) in &route.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&route.body).await;
                });
            }
        });
        Fixture {
            address,
            connections,
            requests,
        }
    }

    const ACME_PAGE: &str = r#"<!doctype html><html><head>
        <title>Acme Robotics | Home</title>
        <meta property="og:site_name" content="Acme Robotics">
        <meta name="description" content="Acme Robotics builds warehouse robots for mid-sized retailers. Founded in 2009.">
        </head><body><p>Hello</p></body></html>"#;

    #[test]
    fn validate_url_upgrades_trims_and_refuses() {
        for (input, expected) in [
            ("acme.com", "https://acme.com/"),
            ("  acme.com  ", "https://acme.com/"),
            (
                "http://acme.com/about?ref=job#team",
                "https://acme.com/about",
            ),
            ("HTTPS://WWW.Acme.COM/Team", "https://www.acme.com/Team"),
            ("https://acme.com:443/", "https://acme.com/"),
            ("http://acme.com:443/", "https://acme.com/"),
            ("https://acme.com./", "https://acme.com/"),
            ("https://bücher.de", "https://xn--bcher-kva.de/"),
            ("xn--bcher-kva.de", "https://xn--bcher-kva.de/"),
        ] {
            assert_eq!(validate_url(input).unwrap().as_str(), expected, "{input}");
        }
        for input in [
            "https://acme.com:8443/",
            "http://acme.com:8080/",
            "acme.com:8443",
            "https://user@acme.com/",
            "https://user:secret@acme.com/",
            "https://93.184.216.34/",
            "https://192.168.1.1",
            "https://0x7f.1/",
            "https://[2606:4700::1111]/",
            "https://[::1]/",
            "https://intranet",
            "intranet",
            "https://localhost",
            "https://printer.local",
            "https://app.localhost",
            "https://wiki.internal",
            "https://nas.lan",
            "https://router.home.arpa",
            "https://site.test",
            "https://site.invalid",
            "https://acme.example",
            "ftp://acme.com/",
            "file:///C:/Windows/win.ini",
        ] {
            assert_eq!(validate_url(input), Err(Failure::Refused), "{input}");
        }
        let long = format!("https://acme.com/{}", "a".repeat(URL_MAX));
        for input in [
            "",
            "   ",
            "https://",
            "acme com",
            "https://acme com/",
            long.as_str(),
        ] {
            assert_eq!(validate_url(input), Err(Failure::Invalid), "{input}");
        }
    }

    #[test]
    fn is_public_refuses_every_listed_range_and_accepts_its_neighbours() {
        let refused = [
            "0.0.0.0",
            "0.255.255.255",
            "10.0.0.0",
            "10.255.255.255",
            "100.64.0.0",
            "100.127.255.255",
            "127.0.0.1",
            "127.255.255.255",
            "169.254.0.0",
            "169.254.169.254",
            "172.16.0.0",
            "172.31.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.0.0",
            "192.168.255.255",
            "198.18.0.0",
            "198.19.255.255",
            "198.51.100.7",
            "203.0.113.9",
            "224.0.0.1",
            "239.255.255.255",
            "240.0.0.0",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "ff02::1",
            "2001:db8::1",
            "2001:db8:ffff::1",
            "2002::1",
            "2002:ffff::1",
            "2001::1",
            "2001:1ff:ffff::1",
            "1fff:ffff::1",
            "4000::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.5",
            "::ffff:169.254.169.254",
            "64:ff9b::a00:5",
            "64:ff9b::7f00:1",
        ];
        let accepted = [
            "1.0.0.0",
            "9.255.255.255",
            "11.0.0.0",
            "100.63.255.255",
            "100.128.0.0",
            "126.255.255.255",
            "128.0.0.0",
            "169.253.255.255",
            "169.255.0.0",
            "172.15.255.255",
            "172.32.0.0",
            "191.255.255.255",
            "192.0.1.0",
            "192.0.3.0",
            "192.88.98.255",
            "192.88.100.0",
            "192.167.255.255",
            "192.169.0.0",
            "198.17.255.255",
            "198.20.0.0",
            "198.51.99.255",
            "198.51.101.0",
            "203.0.112.255",
            "203.0.114.0",
            "223.255.255.255",
            "93.184.216.34",
            "2000::1",
            "2001:200::1",
            "2001:db7:ffff::1",
            "2001:db9::1",
            "2003::1",
            "2606:4700::1111",
            "3fff:ffff::1",
            "::ffff:93.184.216.34",
            "64:ff9b::5db8:d822",
        ];
        for address in refused {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in accepted {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn redirects_are_resolved_checked_and_limited() {
        let policy = Policy::production();
        let current = page("https://acme.com/en/start");
        for (location, expected) in [
            ("../about", "https://acme.com/about"),
            ("/team?x=1#y", "https://acme.com/team"),
            ("http://acme.com/plain", "https://acme.com/plain"),
            ("https://www.acme.de/", "https://www.acme.de/"),
        ] {
            let mut redirects = 0;
            assert_eq!(
                policy
                    .redirect(&current, location, &mut redirects)
                    .unwrap()
                    .as_str(),
                expected,
                "{location}"
            );
            assert_eq!(redirects, 1);
        }
        for location in [
            "https://10.0.0.5/",
            "https://127.0.0.1/admin",
            "http://[::1]/",
            "//printer.local/",
            "https://intranet/",
            "https://user@acme.com/",
            "https://acme.com:8443/",
            "file:///etc/passwd",
        ] {
            let mut redirects = 0;
            assert_eq!(
                policy.redirect(&current, location, &mut redirects),
                Err(Failure::Refused),
                "{location}"
            );
        }
        let mut redirects = REDIRECT_MAX;
        assert_eq!(
            policy.redirect(&current, "/fourth", &mut redirects),
            Err(Failure::Unavailable)
        );
    }

    #[test]
    fn extract_prefers_json_ld_then_og_then_meta() {
        let base = page("https://acme.com/");
        let json_ld = r#"<script type="application/ld+json">
            {"@context":"https://schema.org","@graph":[
              {"@type":"WebSite","description":"Not the company, just the website itself."},
              {"@type":["Corporation"],"name":"Acme","description":"Acme makes route planning software for regional bakeries."}
            ]}</script>"#;
        let og = r#"<meta property="og:description" content="Acme builds logistics tools for bakeries in Austria.">"#;
        let meta = r#"<meta name="description" content="Acme offers delivery planning for small bakeries.">"#;
        assert_eq!(
            extract(json_ld, &base).description.as_deref(),
            Some("Acme makes route planning software for regional bakeries.")
        );
        assert_eq!(
            extract(&format!("{meta}{og}"), &base)
                .description
                .as_deref(),
            Some("Acme builds logistics tools for bakeries in Austria.")
        );
        assert_eq!(
            extract(meta, &base).description.as_deref(),
            Some("Acme offers delivery planning for small bakeries.")
        );
        assert_eq!(
            extract(&format!("{meta}{og}{json_ld}"), &base)
                .description
                .as_deref(),
            Some("Acme makes route planning software for regional bakeries.")
        );
        // A description that is too short counts as missing.
        let short = r#"<meta property="og:description" content="Welcome!">"#;
        assert_eq!(
            extract(&format!("{short}{meta}"), &base)
                .description
                .as_deref(),
            Some("Acme offers delivery planning for small bakeries.")
        );
    }

    #[test]
    fn extract_reads_names_and_cleans_values() {
        let base = page("https://acme.com/");
        let extracted = extract(ACME_PAGE, &base);
        assert_eq!(extracted.name.as_deref(), Some("Acme Robotics"));
        for (title, name) in [
            ("<title>Northwind | Home</title>", "Northwind"),
            (
                "<title> Northwind  Traders - Start </title>",
                "Northwind Traders",
            ),
            ("<title>Contoso – Robots</title>", "Contoso"),
            (
                "<title>Fabrikam &amp; Partners</title>",
                "Fabrikam & Partners",
            ),
        ] {
            assert_eq!(extract(title, &base).name.as_deref(), Some(name), "{title}");
        }
        let entities = r#"<meta name="description" content="Smith &amp; Wesson &quot;builds&quot;
            tools&#9;for	everyone.">"#;
        assert_eq!(
            extract(entities, &base).description.as_deref(),
            Some("Smith & Wesson \"builds\" tools for everyone.")
        );
        let long = format!(
            r#"<meta name="description" content="Acme {}">"#,
            "x".repeat(900)
        );
        assert_eq!(
            extract(&long, &base).description.unwrap().chars().count(),
            DESCRIPTION_MAX
        );
    }

    #[test]
    fn extract_survives_broken_markup_filler_and_bad_bytes() {
        let base = page("https://acme.com/");
        // Unclosed elements before the tag still parse; an unterminated
        // title or tag at the end yields nothing and does not panic.
        let unclosed = r#"<div><p><span><meta name="description" content="Acme builds robots for small warehouses."><title>Acme"#;
        let extracted = extract(unclosed, &base);
        assert_eq!(
            extracted.description.as_deref(),
            Some("Acme builds robots for small warehouses.")
        );
        assert_eq!(extracted.name, None);
        assert_eq!(
            extract(
                r#"<meta name="description" content="Acme builds robots"#,
                &base
            ),
            Extracted::default()
        );
        // A tag inside an ordinary script is script text, not markup.
        let script = r#"<script>document.write('<meta name="description" content="Injected text that is long enough.">')</script>"#;
        assert_eq!(extract(script, &base).description, None);
        let filler = format!(
            "{}<meta name=\"description\" content=\"Acme builds robots for small warehouses.\">",
            "<p>filler</p>".repeat(BODY_MAX / 13 + 1)
        );
        assert!(filler.len() > BODY_MAX);
        assert_eq!(
            extract(&filler, &base).description.as_deref(),
            Some("Acme builds robots for small warehouses.")
        );
        let bytes = b"<meta name=\"description\" content=\"Acme builds robots for caf\xe9s and warehouses.\">";
        assert_eq!(
            extract(&String::from_utf8_lossy(bytes), &base).description,
            None
        );
    }

    #[test]
    fn extract_offers_a_same_host_about_link_only_without_a_description() {
        let base = page("https://acme.com/");
        let links = r#"<a href="https://other.com/about">x</a><a href="/careers">y</a><a href="/Ueber-Uns#team">z</a><a href="/about">w</a>"#;
        assert_eq!(
            extract(links, &base).about_link.map(String::from),
            Some("https://acme.com/Ueber-Uns#team".to_string())
        );
        assert_eq!(
            extract(&format!("{links}{ACME_PAGE}"), &base).about_link,
            None
        );
        assert_eq!(extract("<p>nothing</p>", &base), Extracted::default());
    }

    #[test]
    fn candidates_come_from_links_in_posting_order() {
        let posting = "Apply at https://jobs.lever.co/acme or https://boards.greenhouse.io/acme.\n\
            Learn more: https://www.Acme-Robotics.com/team, http://careers.acme-robotics.com.\n\
            Mail jobs@acme.de or info@www.mailonly.com. Visit www.northwind.io!\n\
            Follow https://de.linkedin.com/company/acme, https://x.com/acme, https://bit.ly/abc,\n\
            https://t.co/x, https://www.youtube.com/acme, https://acme.personio.de/jobs.\n\
            Internal: https://192.168.0.1/, https://printer.local, http://intranet/.\n\
            Also [our blog](https://blog.contoso.com/post) and https://fabrikam.org.";
        assert_eq!(
            website_candidates(posting),
            vec!["acme-robotics.com", "northwind.io", "blog.contoso.com"]
        );
        assert_eq!(
            website_candidates(
                "See www.careers.acme.com and https://jobs.com and https://apply.acme.com"
            ),
            vec!["careers.acme.com", "jobs.com", "acme.com"]
        );
        assert!(website_candidates("Write to hr@acme.com or visit our office.").is_empty());
    }

    #[tokio::test]
    async fn fetch_reads_a_fixture_page_with_fixed_headers() {
        let fixture = serve(vec![html("/start", ACME_PAGE)]).await;
        let policy = Policy::for_fixture(fixture.address, vec![]);
        let found = fetch(&policy, &fixture.url("/start?ref=job#top"))
            .await
            .unwrap();
        assert_eq!(
            found,
            Found {
                name: Some("Acme Robotics".into()),
                focus: Some("builds warehouse robots for mid-sized retailers".into()),
                source_text:
                    "Acme Robotics builds warehouse robots for mid-sized retailers. Founded in 2009."
                        .into(),
                source_url: fixture.url("/start"),
            }
        );
        let requests = fixture.requests();
        assert_eq!(requests.len(), 1);
        let request = requests[0].to_ascii_lowercase();
        assert!(request.starts_with("get /start http/1.1\r\n"), "{request}");
        assert!(request.contains(&format!(
            "user-agent: {}\r\n",
            CLIENT_NAME.to_ascii_lowercase()
        )));
        assert!(request.contains("accept: text/html\r\n"));
        assert!(request.contains("accept-encoding: identity\r\n"));
        for header in ["cookie", "referer", "authorization", "from:"] {
            assert!(!request.contains(header), "{header}");
        }
    }

    #[tokio::test]
    async fn fetch_follows_up_to_three_redirects() {
        let fixture = serve_with(|url| {
            vec![
                redirect("/", 301, "/one".into()),
                redirect("/one", 302, url("/two")),
                redirect("/two", 308, "three".into()),
                html("/three", ACME_PAGE),
                redirect("/loop1", 307, "/loop2".into()),
                redirect("/loop2", 303, "/loop3".into()),
                redirect("/loop3", 302, "/loop4".into()),
                redirect("/loop4", 302, "/three".into()),
            ]
        })
        .await;
        let policy = Policy::for_fixture(fixture.address, vec![]);
        let found = fetch(&policy, &fixture.url("/")).await.unwrap();
        assert_eq!(found.source_url, fixture.url("/three"));
        assert_eq!(fixture.requests().len(), 4);
        assert_eq!(
            fetch(&policy, &fixture.url("/loop1")).await,
            Err(Failure::Unavailable)
        );
        // The fourth redirect is refused before its target is requested.
        assert_eq!(fixture.requests().len(), 8);
    }

    #[tokio::test]
    async fn fetch_reads_at_most_one_mebibyte() {
        let description =
            r#"<meta name="description" content="Acme builds robots for small warehouses.">"#;
        let filler = "<p>filler</p>".repeat(BODY_MAX * 3 / 2 / 13);
        let fixture = serve(vec![
            html("/early", format!("{description}{filler}")),
            html("/late", format!("{filler}{description}")),
        ])
        .await;
        let policy = Policy::for_fixture(fixture.address, vec![]);
        assert_eq!(
            fetch(&policy, &fixture.url("/early"))
                .await
                .unwrap()
                .source_text,
            "Acme builds robots for small warehouses."
        );
        assert_eq!(
            fetch(&policy, &fixture.url("/late")).await,
            Err(Failure::Empty)
        );
    }

    #[tokio::test]
    async fn slow_servers_and_unreadable_answers_fail_with_fixed_errors() {
        let slow = |path| Route {
            delay: Duration::from_secs(3),
            ..html(path, ACME_PAGE)
        };
        let fixture = serve(vec![
            slow("/slow"),
            Route {
                headers: vec![("Content-Type", "application/json".into())],
                ..html("/json", ACME_PAGE)
            },
            Route {
                headers: vec![],
                ..html("/untyped", ACME_PAGE)
            },
            Route {
                headers: vec![("Content-Type", "APPLICATION/XHTML+XML".into())],
                ..html("/xhtml", ACME_PAGE)
            },
            Route {
                status: 500,
                ..html("/broken", ACME_PAGE)
            },
            Route {
                status: 203,
                ..html("/partial", ACME_PAGE)
            },
            Route {
                headers: vec![],
                ..redirect("/no-location", 302, String::new())
            },
            html("/empty", "<p>No metadata here.</p>"),
        ])
        .await;
        let policy = Policy::for_fixture(fixture.address, vec![]);
        for (path, expected) in [
            ("/slow", Failure::Unreachable),
            ("/json", Failure::Unavailable),
            ("/untyped", Failure::Unavailable),
            ("/broken", Failure::Unavailable),
            ("/partial", Failure::Unavailable),
            ("/missing", Failure::Unavailable),
            ("/no-location", Failure::Unavailable),
            ("/empty", Failure::Empty),
        ] {
            assert_eq!(
                fetch(&policy, &fixture.url(path)).await,
                Err(expected),
                "{path}"
            );
        }
        assert!(fetch(&policy, &fixture.url("/xhtml")).await.is_ok());
        // The overall deadline also ends a lookup whose single request is
        // still within its own timeout.
        let impatient = Policy {
            request_timeout: Duration::from_secs(10),
            deadline: Duration::from_millis(300),
            ..Policy::for_fixture(fixture.address, vec![])
        };
        assert_eq!(
            fetch(&impatient, &fixture.url("/slow")).await,
            Err(Failure::Unreachable)
        );
    }

    #[tokio::test]
    async fn an_about_page_supplies_a_missing_description() {
        let fixture = serve_with(|url| {
            vec![
                html(
                    "/",
                    r#"<title>Acme Robotics - Home</title><a href="https://other.com/about">Elsewhere</a><a href="/about-us?x=1">About</a>"#,
                ),
                html(
                    "/about-us",
                    r#"<meta property="og:description" content="We build warehouse robots for mid-sized retailers.">"#,
                ),
                html("/plain", r#"<a href="/company">Company</a>"#),
                redirect("/company", 302, url("/also-empty")),
                html("/also-empty", "<p>Still nothing.</p>"),
            ]
        })
        .await;
        let policy = Policy::for_fixture(fixture.address, vec![]);
        assert_eq!(
            fetch(&policy, &fixture.url("/")).await.unwrap(),
            Found {
                name: Some("Acme Robotics".into()),
                focus: Some("builds warehouse robots for mid-sized retailers".into()),
                source_text: "We build warehouse robots for mid-sized retailers.".into(),
                source_url: fixture.url("/about-us"),
            }
        );
        let requests = fixture.requests();
        assert!(requests
            .iter()
            .any(|request| request.starts_with("GET /about-us HTTP/1.1")));
        assert!(!requests.iter().any(|request| request.contains("x=1")));
        assert_eq!(
            fetch(&policy, &fixture.url("/plain")).await,
            Err(Failure::Empty)
        );
    }

    #[tokio::test]
    async fn cancelling_ends_a_running_lookup() {
        let fixture = serve(vec![Route {
            delay: Duration::from_secs(3),
            ..html("/slow", ACME_PAGE)
        }])
        .await;
        let policy = Policy {
            request_timeout: Duration::from_secs(10),
            ..Policy::for_fixture(fixture.address, vec![])
        };
        let (sender, receiver) = watch::channel(false);
        let cancel = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            sender.send(true).unwrap();
            sender
        });
        let started = std::time::Instant::now();
        assert_eq!(
            fetch_until_cancelled(&policy, &fixture.url("/slow"), receiver).await,
            Err(Failure::Cancelled)
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(cancel.await.unwrap());
        // A lookup that is never cancelled runs to completion.
        let fixture = serve(vec![html("/", ACME_PAGE)]).await;
        let policy = Policy::for_fixture(fixture.address, vec![]);
        let (sender, receiver) = watch::channel(false);
        assert!(fetch_until_cancelled(&policy, &fixture.url("/"), receiver)
            .await
            .is_ok());
        drop(sender);
    }

    #[tokio::test]
    async fn private_addresses_are_refused_before_any_connection() {
        // Pinned addresses use the listener's port, so a guard that let one
        // through would show up as a connection.
        let fixture = serve(vec![html("/", ACME_PAGE)]).await;
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        for addresses in [
            vec![local],
            vec!["10.0.0.5".parse().unwrap()],
            vec!["169.254.169.254".parse().unwrap()],
            vec!["::1".parse().unwrap()],
            vec!["::ffff:127.0.0.1".parse().unwrap()],
            vec!["93.184.216.34".parse().unwrap(), local],
        ] {
            let policy = Policy::guarded(
                vec![("acme-corp.com", addresses.clone())],
                fixture.address.port(),
            );
            assert_eq!(
                fetch(&policy, "https://acme-corp.com/").await,
                Err(Failure::Refused),
                "{addresses:?}"
            );
        }
        let unresolved = Policy::guarded(vec![], fixture.address.port());
        assert_eq!(
            fetch(&unresolved, "acme-corp.com").await,
            Err(Failure::Unreachable)
        );
        assert_eq!(fixture.connections(), 0);
    }

    #[tokio::test]
    async fn redirects_to_private_targets_are_refused_after_one_request() {
        let fixture = serve_with(|url| {
            vec![
                redirect("/to-name", 302, "https://intranet-corp.com/".into()),
                redirect(
                    "/to-literal",
                    302,
                    url("/").replace(FIXTURE_HOST, "127.0.0.1"),
                ),
                redirect("/to-local", 301, "https://wiki.internal/".into()),
                html("/", ACME_PAGE),
            ]
        })
        .await;
        let policy = Policy::for_fixture(
            fixture.address,
            vec![("intranet-corp.com", vec!["127.0.0.1".parse().unwrap()])],
        );
        for (count, path) in ["/to-name", "/to-literal", "/to-local"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                fetch(&policy, &fixture.url(path)).await,
                Err(Failure::Refused),
                "{path}"
            );
            assert_eq!(fixture.connections(), count + 1, "{path}");
        }
    }

    #[test]
    fn failures_map_to_fixed_codes_and_results_serialise_in_camel_case() {
        for (failure, code) in [
            (Failure::Invalid, "company_url_invalid"),
            (Failure::Refused, "company_url_refused"),
            (Failure::Unreachable, "company_site_unreachable"),
            (Failure::Unavailable, "company_site_unavailable"),
            (Failure::Empty, "company_site_empty"),
            (Failure::Cancelled, "cancelled"),
        ] {
            assert_eq!(StorageError::from(failure).code, code);
        }
        let value = serde_json::to_value(Found {
            name: None,
            focus: None,
            source_text: "Acme builds robots.".into(),
            source_url: "https://acme.com/".into(),
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "name": null, "focus": null,
                "sourceText": "Acme builds robots.", "sourceUrl": "https://acme.com/"
            })
        );
    }

    #[test]
    fn source_urls_that_are_not_plain_fall_back_to_the_origin() {
        let extracted = Extracted {
            name: Some("Acme_Corp".into()),
            description: Some("Acme builds robots for warehouses.".into()),
            about_link: None,
        };
        let found = found(extracted, &page("https://acme.com/en/about_us")).unwrap();
        assert_eq!(found.source_url, "https://acme.com/");
        assert_eq!(found.name, None);
        assert_eq!(
            super::found(Extracted::default(), &page("https://acme.com/")),
            Err(Failure::Empty)
        );
    }
}
