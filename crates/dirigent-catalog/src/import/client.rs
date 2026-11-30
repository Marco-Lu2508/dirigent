//! The registry snapshot on disk, its conditional refresh over HTTP, and the add-dialog views of registry agents.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use dirigent_types::catalog::{InstallMethod, RegistryAgentView, RegistryInfo};
use dirigent_types::ids::AgentId;

use super::registry::{RegistryDoc, host_targets, parse_registry};
use crate::builtin::Catalog;
use crate::platform::PlatformKey;

const SNAPSHOT: &str = "registry.json";
const ETAG: &str = ".etag";

/// Keeps the registry snapshot in the cache directory and refreshes it with `If-None-Match`.
///
/// A refresh that cannot reach the registry leaves the last snapshot in place and reports `offline`.
#[derive(Debug, Clone)]
pub struct RegistryClient {
    cache_dir: PathBuf,
    url: String,
    http: reqwest::Client,
}

impl RegistryClient {
    /// A client that stores its snapshot under `cache_dir` and fetches `url`.
    ///
    /// # Errors
    ///
    /// Returns the HTTP client's build error text when the client cannot be built.
    pub fn new(cache_dir: PathBuf, url: String) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| e.without_url().to_string())?;
        Ok(Self { cache_dir, url, http })
    }

    /// The last stored registry, or `None` when no refresh ever succeeded.
    #[must_use]
    pub fn snapshot(&self) -> Option<RegistryDoc> {
        let text = std::fs::read_to_string(self.cache_dir.join(SNAPSHOT)).ok()?;
        parse_registry(&text).ok()
    }

    /// Fetches the registry. A 304 keeps the stored snapshot; any failure returns `offline` with the snapshot.
    pub async fn refresh(&self) -> RegistryInfo {
        let etag = std::fs::read_to_string(self.cache_dir.join(ETAG)).ok();
        let mut request = self.http.get(&self.url);
        if let Some(tag) = etag.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            request = request.header(reqwest::header::IF_NONE_MATCH, tag);
        }
        match request.send().await {
            Err(e) => self.offline(&e.without_url().to_string()),
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_MODIFIED => self.info(false, None),
            Ok(resp) if !resp.status().is_success() => {
                self.offline(&format!("HTTP {}", resp.status().as_u16()))
            }
            Ok(resp) => {
                let new_etag = resp
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                match resp.text().await {
                    Err(e) => self.offline(&e.without_url().to_string()),
                    Ok(body) => self.store(&body, new_etag.as_deref()),
                }
            }
        }
    }

    fn store(&self, body: &str, etag: Option<&str>) -> RegistryInfo {
        let doc = match parse_registry(body) {
            Ok(doc) => doc,
            Err(e) => return self.offline(&e.to_string()),
        };
        if std::fs::create_dir_all(&self.cache_dir).is_err() {
            return self.offline("cannot write the registry cache");
        }
        let written = write_atomic(&self.cache_dir.join(SNAPSHOT), body.as_bytes()).is_ok()
            && etag.is_none_or(|tag| write_atomic(&self.cache_dir.join(ETAG), tag.as_bytes()).is_ok());
        if !written {
            return self.offline("cannot write the registry cache");
        }
        RegistryInfo { fetched_at_ms: now_ms(), count: doc.agents.len(), offline: false, error: None }
    }

    fn offline(&self, reason: &str) -> RegistryInfo {
        let count = self.snapshot().map_or(0, |doc| doc.agents.len());
        let fetched_at_ms = file_time_ms(&self.cache_dir.join(SNAPSHOT));
        RegistryInfo { fetched_at_ms, count, offline: true, error: Some(reason.to_owned()) }
    }

    fn info(&self, offline: bool, error: Option<String>) -> RegistryInfo {
        let count = self.snapshot().map_or(0, |doc| doc.agents.len());
        RegistryInfo { fetched_at_ms: file_time_ms(&self.cache_dir.join(SNAPSHOT)), count, offline, error }
    }
}

/// Writes through a temporary file and a rename, so a reader never sees half a snapshot.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

fn now_ms() -> Option<i64> {
    let elapsed = UNIX_EPOCH.elapsed().ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

fn file_time_ms(path: &Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let elapsed = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

/// The registry agents as the add dialog lists them, for `host`. `added` holds the registry ids already added.
#[must_use]
pub fn registry_views<S: std::hash::BuildHasher>(
    doc: &RegistryDoc,
    host: &PlatformKey,
    cat: &Catalog,
    added: &HashSet<String, S>,
) -> Vec<RegistryAgentView> {
    doc.agents
        .iter()
        .map(|a| {
            let targets = host_targets(&a.distribution.binary, host);
            let mut methods = Vec::new();
            if !targets.is_empty() {
                methods.push(InstallMethod::Binary);
            }
            if a.distribution.npx.is_some() {
                methods.push(InstallMethod::Npm);
            }
            if a.distribution.uvx.is_some() {
                methods.push(InstallMethod::Uv);
            }
            RegistryAgentView {
                registry_id: a.id.clone(),
                name: a.name.clone(),
                description: a.description.clone(),
                version: a.version.clone(),
                license: a.license.clone(),
                website: a.website.clone().or_else(|| a.repository.clone()),
                runs_here: !methods.is_empty(),
                built_in_as: cat.by_registry_id(&a.id).map(|spec| AgentId::new(spec.id.as_str())),
                added: added.contains(&a.id),
                has_checksums: !targets.is_empty() && targets.iter().all(|(_, t)| t.sha256.is_some()),
                methods,
            }
        })
        .collect()
}
