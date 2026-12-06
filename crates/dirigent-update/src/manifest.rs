//! The signed update manifest and the URL rules that go with it (plan P5 section 5: HTTPS only, no redirect).

use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::UpdateError;

/// Largest manifest accepted, in bytes. Manifests are small JSON documents.
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Largest artifact accepted, in bytes.
pub const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

/// The part of a release that the signature covers. Only read after the signature verifies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The version the artifact installs, dotted numbers such as `1.4.2`.
    pub version: String,
    /// HTTPS URL of the artifact.
    pub artifact_url: String,
    /// Lowercase or uppercase hex SHA-256 of the artifact.
    pub sha256: String,
    /// Exact size of the artifact in bytes.
    pub size: u64,
}

/// Parses manifest bytes. Call only after the signature over these bytes has verified.
pub fn parse(bytes: &[u8]) -> Result<Manifest, UpdateError> {
    serde_json::from_slice(bytes).map_err(|err| UpdateError::BadManifest(err.to_string()))
}

/// Reads at most `limit` bytes; anything longer is refused rather than truncated.
pub fn read_limited(reader: impl Read, limit: u64) -> Result<Vec<u8>, UpdateError> {
    let mut buf = Vec::new();
    reader.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(UpdateError::TooLarge { limit });
    }
    Ok(buf)
}

/// Splits an `https://` URL into its host, without userinfo, port or brackets. `None` for any other URL.
#[must_use]
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    if host.is_empty() { None } else { Some(host.to_ascii_lowercase()) }
}

/// Refuses any URL that is not `https://` with a host.
pub fn require_https(url: &str) -> Result<(), UpdateError> {
    host_of(url).map(|_| ()).ok_or(UpdateError::InsecureUrl)
}

/// Refuses a response whose final URL is not HTTPS or names another host than the one requested.
pub fn ensure_same_host(requested: &str, final_url: &str) -> Result<(), UpdateError> {
    let wanted = host_of(requested).ok_or(UpdateError::InsecureUrl)?;
    let got = host_of(final_url).ok_or(UpdateError::InsecureUrl)?;
    if wanted == got { Ok(()) } else { Err(UpdateError::HostChanged) }
}
