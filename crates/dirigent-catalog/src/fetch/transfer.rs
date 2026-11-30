//! Network transfer: redirects checked hop by hop, addresses pinned after the policy check, and a streamed body
//! with size, stall and sha256 checks. Nothing reaches the cache until its hash is verified.

use std::error::Error as _;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use reqwest::{Client, Url, header, redirect::Policy};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::Progress;
use super::policy::{DownloadPolicy, Mirror, address_allowed, check_scheme, redacted};
use crate::error::FetchError;

/// A verified file stored under its content hash.
pub(super) struct Downloaded {
    pub path: PathBuf,
    pub sha256: String,
    pub bytes: u64,
}

/// Downloads `url` into `downloads/<sha256>`. With `expected`, a different hash is an error and nothing is kept.
pub(super) async fn download(
    url: &str,
    policy: &DownloadPolicy,
    mirror: &Mirror,
    downloads: &Path,
    expected: Option<&str>,
    progress: &dyn Fn(Progress),
) -> Result<Downloaded, FetchError> {
    let response = open(url, policy, mirror).await?;
    store(response, policy, downloads, expected, progress).await
}

/// Follows redirects one hop at a time. Every hop is scheme-checked, resolved, checked against the address
/// policy, and then pinned, so the connection cannot reach an address that was not checked.
async fn open(
    start: &str,
    policy: &DownloadPolicy,
    mirror: &Mirror,
) -> Result<reqwest::Response, FetchError> {
    let mut url = Url::parse(start).map_err(|_| FetchError::InvalidUrl("malformed URL".into()))?;
    let max = u32::from(policy.max_redirects);
    for hop in 0..=max {
        check_scheme(&url, mirror)?;
        let host = url.host_str().ok_or_else(|| FetchError::InvalidUrl(redacted(&url)))?.to_owned();
        let addrs = resolve_checked(&url, &host, policy).await?;
        let client = build_client(&host, &addrs, policy)?;
        let response = client.get(url.clone()).send().await.map_err(map_err)?;
        let status = response.status();
        if !status.is_redirection() {
            if !status.is_success() {
                return Err(FetchError::Status(status.as_u16()));
            }
            return Ok(response);
        }
        if hop == max {
            return Err(FetchError::TooManyRedirects(policy.max_redirects));
        }
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(FetchError::Status(status.as_u16()))?;
        url = url.join(location).map_err(|_| FetchError::InvalidUrl("bad redirect target".into()))?;
    }
    Err(FetchError::TooManyRedirects(policy.max_redirects))
}

/// Resolves the host and refuses the hop if any address is blocked by policy.
async fn resolve_checked(
    url: &Url,
    host: &str,
    policy: &DownloadPolicy,
) -> Result<Vec<SocketAddr>, FetchError> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().ok_or_else(|| FetchError::InvalidUrl(redacted(url)))?;
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((bare, port))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))?
        .collect();
    if addrs.is_empty() {
        return Err(FetchError::Network("host has no addresses".into()));
    }
    if let Some(bad) = addrs.iter().find(|a| !address_allowed(a.ip(), policy)) {
        return Err(FetchError::BlockedAddress(bad.ip()));
    }
    Ok(addrs)
}

/// A client for one hop: no automatic redirects, the checked addresses pinned, and the connect and stall limits.
fn build_client(host: &str, addrs: &[SocketAddr], policy: &DownloadPolicy) -> Result<Client, FetchError> {
    // Installs ring as the process crypto provider. Returns Err when one is already installed; that is fine.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    Client::builder()
        .redirect(Policy::none())
        .connect_timeout(policy.connect_timeout)
        .read_timeout(policy.stall_timeout)
        .resolve_to_addrs(bare, addrs)
        .build()
        .map_err(|e| FetchError::ClientInit(e.without_url().to_string()))
}

/// Maps transport errors without their URL. A stall or connect timeout is `Timeout`; a cut-off body is `Incomplete`.
fn map_err(e: reqwest::Error) -> FetchError {
    if e.is_timeout() || chain_has_timeout(&e) {
        FetchError::Timeout
    } else if e.is_body() || e.is_decode() {
        FetchError::Incomplete
    } else {
        FetchError::Network(e.without_url().to_string())
    }
}

fn chain_has_timeout(e: &reqwest::Error) -> bool {
    let mut source = e.source();
    while let Some(err) = source {
        if err.downcast_ref::<io::Error>().is_some_and(|io| io.kind() == io::ErrorKind::TimedOut) {
            return true;
        }
        source = err.source();
    }
    false
}

/// Streams the body into a `.part` file while hashing, then renames it to its hash. The `.part` file is removed
/// on every failure path.
async fn store(
    response: reqwest::Response,
    policy: &DownloadPolicy,
    downloads: &Path,
    expected: Option<&str>,
    progress: &dyn Fn(Progress),
) -> Result<Downloaded, FetchError> {
    let total = response.content_length();
    if total.is_some_and(|t| t > policy.max_bytes) {
        return Err(FetchError::TooLarge(policy.max_bytes));
    }
    tokio::fs::create_dir_all(downloads).await?;
    let part = downloads.join(part_name(expected));
    let mut guard = PartGuard { path: Some(part.clone()) };
    let mut file = tokio::fs::File::create(&part).await?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    progress(Progress { downloaded, total });
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(map_err)?;
        downloaded += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if downloaded > policy.max_bytes {
            return Err(FetchError::TooLarge(policy.max_bytes));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        progress(Progress { downloaded, total });
    }
    file.flush().await?;
    drop(file);
    if total.is_some_and(|t| downloaded < t) {
        return Err(FetchError::Incomplete);
    }
    let actual = hex(hasher.finalize());
    if let Some(exp) = expected.filter(|exp| *exp != actual) {
        return Err(FetchError::ChecksumMismatch { expected: exp.to_owned(), actual });
    }
    let path = downloads.join(&actual);
    tokio::fs::rename(&part, &path).await?;
    guard.path = None;
    Ok(Downloaded { path, sha256: actual, bytes: downloaded })
}

/// Hashes a file on a blocking thread and returns its lowercase sha256.
pub(super) async fn hash_file(path: PathBuf) -> io::Result<String> {
    tokio::task::spawn_blocking(move || -> io::Result<String> {
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0_u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hex(hasher.finalize()))
    })
    .await
    .map_err(io::Error::other)?
}

fn part_name(expected: Option<&str>) -> String {
    if let Some(sha) = expected {
        format!("{sha}.part")
    } else {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!(".tmp-{}-{nanos}.part", std::process::id())
    }
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    bytes.as_ref().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Removes the `.part` file when a download fails before it is renamed.
struct PartGuard {
    path: Option<PathBuf>,
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}
