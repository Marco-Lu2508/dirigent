//! Download engine: cache lookup, read-only seed directories, then the network. Every network result is stored under
//! its sha256 and the hash is checked before the file is handed out.

mod policy;
mod transfer;

use std::path::{Path, PathBuf};

use crate::error::FetchError;

pub use policy::{DownloadPolicy, Mirror};

/// What a caller asks for: where to get the bytes and, when pinned, the sha256 they must have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    /// Artifact URL. The mirror rewrites apply to it before it is contacted.
    pub url: String,
    /// Expected lowercase or uppercase sha256 hex. `None` returns the computed hash (trust on first use).
    pub sha256: Option<String>,
    /// Human label for progress and error messages.
    pub label: String,
}

/// Where a fetched file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchSource {
    /// Already in the download cache.
    Cache,
    /// Found in one of the read-only seed directories.
    Seed,
    /// Downloaded from the network.
    Network,
}

/// A verified file under its content hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// Path to the file inside the cache or a seed directory. Never a partial file.
    pub path: PathBuf,
    /// Lowercase sha256 of the file.
    pub sha256: String,
    /// Size of the file in bytes.
    pub bytes: u64,
    /// Where the bytes came from.
    pub source: FetchSource,
}

/// Download progress for one request. `total` is `None` when the server sends no length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Bytes received so far.
    pub downloaded: u64,
    /// Expected total in bytes, if known.
    pub total: Option<u64>,
}

/// Fetches artifacts through the cache, the seed directories and the network, in that order.
#[derive(Debug, Clone)]
pub struct Downloader {
    cache_dir: PathBuf,
    policy: DownloadPolicy,
    mirror: Mirror,
    seed_dirs: Vec<PathBuf>,
}

impl Downloader {
    /// `cache_dir` is the cache root; downloads live in `cache_dir/downloads/<sha256>`. Seed directories use the
    /// same `<sha256>` layout and are only read.
    #[must_use]
    pub fn new(cache_dir: PathBuf, policy: DownloadPolicy, mirror: Mirror, seed_dirs: Vec<PathBuf>) -> Self {
        Self { cache_dir, policy, mirror, seed_dirs }
    }

    fn downloads(&self) -> PathBuf {
        self.cache_dir.join("downloads")
    }

    /// Returns a verified file for `req`. Cache and seed hits make no network request.
    pub async fn fetch(&self, req: FetchRequest, progress: &dyn Fn(Progress)) -> Result<Fetched, FetchError> {
        let expected = req.sha256.as_deref().map(normalise).transpose()?;
        if let Some(sha) = &expected
            && let Some(hit) = self.local(sha).await?
        {
            return Ok(hit);
        }
        let url = self.mirror.rewrite(&req.url);
        let got = transfer::download(
            &url,
            &self.policy,
            &self.mirror,
            &self.downloads(),
            expected.as_deref(),
            progress,
        )
        .await?;
        Ok(Fetched { path: got.path, sha256: got.sha256, bytes: got.bytes, source: FetchSource::Network })
    }

    /// Looks for `<sha>` in the cache, then in each seed directory. A hit is re-hashed before it is returned, so a
    /// corrupted cache file is never used.
    async fn local(&self, sha: &str) -> Result<Option<Fetched>, FetchError> {
        let candidates = std::iter::once((self.downloads(), FetchSource::Cache))
            .chain(self.seed_dirs.iter().map(|d| (d.clone(), FetchSource::Seed)));
        for (dir, source) in candidates {
            let path = dir.join(sha);
            let Some(bytes) = file_len(&path) else { continue };
            // A file under the wrong name is ignored, not trusted: its content must hash to its name.
            if transfer::hash_file(path.clone()).await? == sha {
                return Ok(Some(Fetched { path, sha256: sha.to_owned(), bytes, source }));
            }
        }
        Ok(None)
    }
}

/// Validates a pinned sha256 and lowercases it. Anything that is not 64 hex digits is refused.
fn normalise(sha: &str) -> Result<String, FetchError> {
    if sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(sha.to_ascii_lowercase())
    } else {
        Err(FetchError::InvalidChecksum)
    }
}

fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file).map(|m| m.len())
}
