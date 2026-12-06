//! Session exports: files under `DIRIGENT_HOME/exports/<session>/<unix-ms>.<ext>`, each reached through a single-use
//! download token that lives ten minutes. Files are capped at 64 MiB and removed after 24 hours.
//!
//! The token map holds at most [`MAX_TOKENS`] live tokens. Expired tokens are pruned when a new one is issued.
//! Tokens are compared with [`crate::auth::constant_time_eq`], the same helper as the access token.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::auth::constant_time_eq;

/// Largest export file, in bytes.
pub const MAX_EXPORT_BYTES: usize = 64 * 1024 * 1024;
/// How long a download token stays valid.
pub const TOKEN_TTL: Duration = Duration::from_mins(10);
/// How long an export file is kept on disk.
pub const FILE_TTL: Duration = Duration::from_hours(24);
/// Most live download tokens at once.
pub const MAX_TOKENS: usize = 1024;

/// Errors of the export store.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The export is larger than [`MAX_EXPORT_BYTES`].
    #[error("export is larger than 64 MiB")]
    TooLarge,
    /// The file could not be written or read.
    #[error("export file I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

/// A redeemed export: its bytes, content type and stored file name (`<unix-ms>.<ext>`).
#[derive(Debug)]
pub struct RedeemedFile {
    /// The file contents.
    pub bytes: Vec<u8>,
    /// The content type, chosen from the file extension.
    pub content_type: &'static str,
    /// The stored file name; it is built from digits and a fixed extension, so it is always header-safe.
    pub file_name: String,
}

/// Content type of an export file by its extension. Markdown gets `text/markdown`; HTML and JSONL keep the
/// `application/octet-stream` they always had, so their download is unchanged.
#[must_use]
pub fn content_type_for(file_name: &str) -> &'static str {
    match file_name.rsplit('.').next() {
        Some("md") => "text/markdown; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A download token and the file it unlocks.
#[derive(Debug, Clone)]
struct Grant {
    path: PathBuf,
    expires: Instant,
}

/// The export store: writes files, issues single-use tokens and removes old files.
#[derive(Debug)]
pub struct ExportStore {
    root: PathBuf,
    ttl: Duration,
    tokens: Mutex<HashMap<String, Grant>>,
}

impl ExportStore {
    /// A store whose files live under `root` (`DIRIGENT_HOME/exports`).
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self::with_ttl(root, TOKEN_TTL)
    }

    /// A store whose tokens live `ttl` instead of [`TOKEN_TTL`] (tests shorten it).
    #[must_use]
    pub fn with_ttl(root: PathBuf, ttl: Duration) -> Self {
        Self { root, ttl, tokens: Mutex::new(HashMap::new()) }
    }

    /// Writes `bytes` as the export of `session` at time `now_ms`, and returns a fresh single-use token for it.
    ///
    /// # Errors
    ///
    /// [`ExportError::TooLarge`] above 64 MiB; [`ExportError::Io`] when the file cannot be written.
    pub fn store(&self, session: &str, ext: &str, now_ms: i64, bytes: &[u8]) -> Result<String, ExportError> {
        if bytes.len() > MAX_EXPORT_BYTES {
            return Err(ExportError::TooLarge);
        }
        let dir = self.root.join(safe_segment(session));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{now_ms}.{}", safe_segment(ext)));
        std::fs::write(&path, bytes)?;
        Ok(self.issue(path))
    }

    /// Issues a token for `path`, pruning expired tokens and refusing to grow past [`MAX_TOKENS`].
    fn issue(&self, path: PathBuf) -> String {
        let token = uuid::Uuid::new_v4().simple().to_string();
        let now = Instant::now();
        let mut map = self.lock();
        map.retain(|_, grant| grant.expires > now);
        // When full, the oldest grant goes so a new export always gets a token.
        while map.len() >= MAX_TOKENS {
            let oldest = map.iter().min_by_key(|(_, grant)| grant.expires).map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    map.remove(&key);
                }
                None => break,
            }
        }
        map.insert(token.clone(), Grant { path, expires: now + self.ttl });
        token
    }

    /// Redeems a token once. Returns the file's bytes, or `None` for an unknown, expired or already used token.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read.
    pub fn redeem(&self, token: &str) -> Result<Option<Vec<u8>>, ExportError> {
        Ok(self.redeem_file(token)?.map(|file| file.bytes))
    }

    /// Redeems a token once, like [`ExportStore::redeem`], and also returns the stored file name (`<unix-ms>.<ext>`).
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read.
    pub fn redeem_file(&self, token: &str) -> Result<Option<RedeemedFile>, ExportError> {
        let Some(path) = self.take_grant(token) else {
            return Ok(None);
        };
        let file_name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let content_type = content_type_for(&file_name);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(RedeemedFile { bytes, content_type, file_name })),
            // The file was swept between issuing the token and redeeming it.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// Consumes the grant of `token` and returns its file path when it is still valid.
    fn take_grant(&self, token: &str) -> Option<PathBuf> {
        let mut map = self.lock();
        // Compare against every live token in constant time; the first match is consumed.
        let key = map.keys().find(|key| constant_time_eq(key, token)).cloned();
        match key.and_then(|key| map.remove(&key)) {
            Some(grant) if grant.expires > Instant::now() => Some(grant.path),
            _ => None,
        }
    }

    /// Removes export files older than [`FILE_TTL`] (by their `<unix-ms>` name) and returns how many were removed.
    ///
    /// # Errors
    ///
    /// Fails if the directory tree cannot be read.
    pub fn sweep(&self, now_ms: i64) -> Result<usize, ExportError> {
        let cutoff = now_ms.saturating_sub(i64::try_from(FILE_TTL.as_millis()).unwrap_or(i64::MAX));
        let mut removed = 0;
        for session in read_dir_or_empty(&self.root)? {
            for file in read_dir_or_empty(&session)? {
                let stamp = file.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<i64>().ok());
                if stamp.is_some_and(|ms| ms < cutoff) {
                    std::fs::remove_file(&file)?;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    /// The token map, recovered if a previous holder panicked.
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Grant>> {
        self.tokens.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Live tokens currently held. Used by tests and status output.
    #[must_use]
    pub fn live_tokens(&self) -> usize {
        let now = Instant::now();
        self.lock().values().filter(|grant| grant.expires > now).count()
    }
}

/// Starts a background task that removes export files older than [`FILE_TTL`], at start-up and then hourly.
pub(crate) fn spawn_sweeper(store: std::sync::Arc<ExportStore>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_hours(1));
        loop {
            tick.tick().await;
            let now = crate::sessions::now_ms();
            let worker = std::sync::Arc::clone(&store);
            match tokio::task::spawn_blocking(move || worker.sweep(now)).await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => tracing::warn!(error = %err, "could not sweep old exports"),
                Err(_) => break,
            }
        }
    });
}

/// Keeps a path segment to ASCII letters, digits, `-` and `_`, so `..` and `/` never reach the file system.
fn safe_segment(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// The entries of a directory, or none when it does not exist.
fn read_dir_or_empty(dir: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| entry.map(|e| e.path())).collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// Test 9 (helper use): tokens are compared with the same constant-time helper as the access token, and the
    /// redeem path has no plain `==` or map lookup on the token text.
    #[test]
    fn redeem_compares_tokens_with_the_constant_time_helper() {
        let source = include_str!("exports.rs");
        // Both `redeem` and `redeem_file` go through `take_grant`, which owns the comparison.
        let grant =
            source.split("fn take_grant").nth(1).and_then(|rest| rest.split("pub fn sweep").next()).unwrap();
        assert!(grant.contains("constant_time_eq(key, token)"), "take_grant must call constant_time_eq");
        assert!(!grant.contains(".get(token)"), "take_grant must not look the token up directly");
        // `redeem` delegates to `redeem_file`, which is the only caller of `take_grant`.
        let redeem = source
            .split("pub fn redeem(")
            .nth(1)
            .and_then(|rest| rest.split("pub fn redeem_file").next())
            .unwrap();
        assert!(redeem.contains("redeem_file"), "redeem must go through redeem_file");
        let redeem_file = source
            .split("pub fn redeem_file(")
            .nth(1)
            .and_then(|rest| rest.split("fn take_grant").next())
            .unwrap();
        assert!(redeem_file.contains("take_grant"), "redeem_file must go through take_grant");
    }

    #[test]
    fn expired_and_used_tokens_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = ExportStore::with_ttl(dir.path().to_path_buf(), Duration::from_millis(30));
        let token = store.store("s1", "html", 1, b"x").unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert!(store.redeem(&token).unwrap().is_none());
        let ttl = ExportStore::new(dir.path().to_path_buf());
        let fresh = ttl.store("s1", "html", 2, b"y").unwrap();
        assert_eq!(ttl.redeem(&fresh).unwrap().as_deref(), Some(&b"y"[..]));
        assert!(ttl.redeem(&fresh).unwrap().is_none());
    }
}
