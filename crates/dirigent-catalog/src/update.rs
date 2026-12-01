//! Update detection: is there a newer version than the installed one, and does this server's catalog vouch for it?

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dirigent_types::catalog::{AgentSpec, InstallMethod, InstallSpec, UpdateOffer};
use semver::Version;
use thiserror::Error;

use crate::install::InstalledRecord;
use crate::uv::pinned_version;

/// The design caches answers for six hours.
pub const DEFAULT_TTL: Duration = Duration::from_hours(6);
/// Largest registry answer that is read.
const MAX_BODY: usize = 16 * 1024 * 1024;

/// The answer of [`UpdateChecker::check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheck {
    /// A newer version, if there is one.
    pub offer: Option<UpdateOffer>,
    /// The registry could not be reached. No offer is made then, not even for the catalog's own pin.
    pub offline: bool,
}

/// Why a check failed although the registry answered or could be built.
#[derive(Debug, Error)]
pub enum UpdateError {
    /// The registry answered with an error status.
    #[error("registry answered HTTP {0}")]
    Status(u16),
    /// The answer is not the expected JSON.
    #[error("unexpected registry answer: {0}")]
    BadAnswer(String),
}

/// Asks npm and `PyPI` for the latest version of an installed package.
#[derive(Debug)]
pub struct UpdateChecker {
    client: reqwest::Client,
    npm_registry: String,
    pypi_index: String,
    ttl: Duration,
    cache: Mutex<HashMap<String, (Instant, String)>>,
}

impl UpdateChecker {
    /// `npm_registry` is the registry base URL; `pypi_index` the base of the `PyPI` JSON API (`https://pypi.org/pypi`).
    #[must_use]
    pub fn new(npm_registry: String, pypi_index: String) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        Self { client, npm_registry, pypi_index, ttl: DEFAULT_TTL, cache: Mutex::new(HashMap::new()) }
    }

    /// Answers are reused for `ttl` instead of six hours.
    #[must_use]
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Compares the installed version with the entry's pin (reviewed) and with the registry's latest (not reviewed).
    /// Prereleases are never offered. Script installs and entries that are not installed get no offer.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError`] when the registry answers, but with an error or something that is not JSON.
    pub async fn check(
        &self,
        spec: &AgentSpec,
        installed: Option<&InstalledRecord>,
    ) -> Result<UpdateCheck, UpdateError> {
        let none = UpdateCheck { offer: None, offline: false };
        let Some(record) = installed else { return Ok(none) };
        let Some(method) = spec.install.iter().find(|m| method_of(m) == record.method) else {
            return Ok(none);
        };
        let (pinned, url) = match method {
            InstallSpec::Binary(b) => (b.version.clone(), None),
            InstallSpec::Npm(n) => (n.version.clone(), Some(self.npm_url(&n.package))),
            InstallSpec::Uv(u) => (pinned_version(&u.version), Some(self.pypi_url(&u.package))),
            InstallSpec::Script(_) => return Ok(none),
        };
        let mut candidates = vec![(pinned.clone(), true)];
        let mut offline = false;
        if let Some(url) = url {
            match self.latest(&url, matches!(method, InstallSpec::Npm(_))).await {
                Ok(latest) => candidates.push((latest.clone(), latest == pinned)),
                Err(Failure::Offline) => offline = true,
                Err(Failure::Other(e)) => return Err(e),
            }
        }
        // An offer that cannot be installed offline would mislead: offline means no offer at all.
        let offer = if offline { None } else { best_offer(&record.version, &candidates) };
        Ok(UpdateCheck { offer, offline })
    }

    fn npm_url(&self, package: &str) -> String {
        format!("{}/{}", self.npm_registry.trim_end_matches('/'), package.replace('/', "%2F"))
    }

    fn pypi_url(&self, package: &str) -> String {
        format!("{}/{package}/json", self.pypi_index.trim_end_matches('/'))
    }

    /// The registry's latest version; a fresh answer within the TTL is reused without a request.
    async fn latest(&self, url: &str, npm: bool) -> Result<String, Failure> {
        if let Ok(cache) = self.cache.lock()
            && let Some((at, version)) = cache.get(url)
            && at.elapsed() < self.ttl
        {
            return Ok(version.clone());
        }
        let response = self.client.get(url).send().await.map_err(|e| failure(&e))?;
        if !response.status().is_success() {
            return Err(Failure::Other(UpdateError::Status(response.status().as_u16())));
        }
        let body = response.bytes().await.map_err(|e| failure(&e))?;
        if body.len() > MAX_BODY {
            return Err(Failure::Other(UpdateError::BadAnswer("the answer is too large".to_owned())));
        }
        let json: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| Failure::Other(UpdateError::BadAnswer(e.to_string())))?;
        let version = if npm { json.pointer("/dist-tags/latest") } else { json.pointer("/info/version") }
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Failure::Other(UpdateError::BadAnswer("no latest version".to_owned())))?
            .to_owned();
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(url.to_owned(), (Instant::now(), version.clone()));
        }
        Ok(version)
    }
}

enum Failure {
    Offline,
    Other(UpdateError),
}

fn failure(e: &reqwest::Error) -> Failure {
    if e.is_connect() || e.is_timeout() {
        Failure::Offline
    } else {
        Failure::Other(UpdateError::BadAnswer(e.to_string()))
    }
}

fn method_of(spec: &InstallSpec) -> InstallMethod {
    match spec {
        InstallSpec::Binary(_) => InstallMethod::Binary,
        InstallSpec::Npm(_) => InstallMethod::Npm,
        InstallSpec::Uv(_) => InstallMethod::Uv,
        InstallSpec::Script(_) => InstallMethod::Script,
    }
}

/// The highest candidate that is newer than `installed` and not a prerelease; reviewed wins a tie.
fn best_offer(installed: &str, candidates: &[(String, bool)]) -> Option<UpdateOffer> {
    let mut best: Option<(&String, bool)> = None;
    for (version, reviewed) in candidates {
        if is_prerelease(version) || !is_newer(version, installed) {
            continue;
        }
        let better = match best {
            None => true,
            Some((current, current_reviewed)) => {
                is_newer(version, current) || (version == current && *reviewed && !current_reviewed)
            }
        };
        if better {
            best = Some((version, *reviewed));
        }
    }
    best.map(|(version, reviewed)| UpdateOffer { version: version.clone(), reviewed, channel: None })
}

/// Reads a version as semver: a leading `v` is dropped and `1` or `1.2` get their missing zeros.
#[must_use]
pub fn parse_version(text: &str) -> Option<Version> {
    let text = text.trim().trim_start_matches('v');
    if let Ok(version) = Version::parse(text) {
        return Some(version);
    }
    let numeric =
        !text.is_empty() && text.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let parts = text.split('.').count();
    if numeric && parts < 3 {
        return Version::parse(&format!("{text}{}", ".0".repeat(3 - parts))).ok();
    }
    None
}

/// True when `candidate` is newer than `installed`. Versions that do not parse count as newer when the text differs.
#[must_use]
pub fn is_newer(candidate: &str, installed: &str) -> bool {
    match (parse_version(candidate), parse_version(installed)) {
        (Some(c), Some(i)) => c > i,
        _ => candidate != installed,
    }
}

fn is_prerelease(version: &str) -> bool {
    parse_version(version).is_some_and(|v| !v.pre.is_empty())
}
