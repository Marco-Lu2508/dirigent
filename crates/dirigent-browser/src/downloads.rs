//! Download policy (P4 PB7): streaming downloads with a hard size cap and a timeout.
//!
//! A download is streamed chunk by chunk into a `<dest>.part` sibling file and renamed to `dest` only
//! when it completes within the cap. Any failure — oversize, timeout, non-success status, transport or
//! I/O error — deletes the partial file, so a refused download never leaves bytes behind under either
//! name. The effective cap is the caller's limit (`0` means the hard cap), never above
//! [`MAX_DOWNLOAD_BYTES`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;
use tokio::io::AsyncWriteExt;
use url::Url;

/// Hard ceiling for one download, in bytes (100 MiB). No caller limit can raise a download above this.
pub const MAX_DOWNLOAD_BYTES: u64 = 100 * 1024 * 1024;

/// Default overall timeout of one download.
pub const DEFAULT_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// Failure of a streaming download. No variant carries the URL or a response body.
#[derive(Debug, Error)]
pub enum DownloadError {
    /// The body passed the size cap — declared up front or crossed while streaming.
    #[error("download is larger than the {limit}-byte limit")]
    TooLarge {
        /// The effective byte limit that was crossed.
        limit: u64,
    },
    /// The download did not finish within the timeout.
    #[error("download timed out")]
    Timeout,
    /// The server answered with a non-success status.
    #[error("download answered with status {0}")]
    Status(u16),
    /// The request could not be sent or the body could not be read.
    #[error("download transport failed")]
    Transport,
    /// Writing, flushing or renaming the file failed.
    #[error("download could not be written to disk")]
    Io,
}

/// Downloads `url` to `dest`, streaming and capped.
///
/// `max_bytes` is the caller's limit; `0` selects [`MAX_DOWNLOAD_BYTES`], and any value is clamped to
/// that hard cap. The whole transfer (connect, headers, body) must finish within `timeout`. Bytes land
/// in a `<dest>.part` file first; on success it is renamed to `dest`, on any error the partial file is
/// deleted. Redirects are not followed.
///
/// # Errors
///
/// [`DownloadError::TooLarge`] when the declared `Content-Length` or the streamed bytes pass the
/// effective limit, [`DownloadError::Timeout`] on timeout, [`DownloadError::Status`] for a non-success
/// answer, [`DownloadError::Transport`] when the request or body read fails, and [`DownloadError::Io`]
/// when the file cannot be written or renamed.
pub async fn download(
    url: &Url,
    dest: &Path,
    max_bytes: u64,
    timeout: Duration,
) -> Result<u64, DownloadError> {
    let limit = effective_limit(max_bytes);
    if let Ok(result) =
        tokio::time::timeout(timeout, download_inner(url.clone(), dest.to_path_buf(), limit)).await
    {
        result
    } else {
        remove_part(dest).await;
        Err(DownloadError::Timeout)
    }
}

/// The cap that applies: the caller's limit, or the hard cap for `0`, never above the hard cap.
fn effective_limit(max_bytes: u64) -> u64 {
    if max_bytes == 0 { MAX_DOWNLOAD_BYTES } else { max_bytes.min(MAX_DOWNLOAD_BYTES) }
}

async fn download_inner(url: Url, dest: PathBuf, limit: u64) -> Result<u64, DownloadError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|_| DownloadError::Transport)?;
    let mut response = client.get(url).send().await.map_err(|_| DownloadError::Transport)?;
    if !response.status().is_success() {
        return Err(DownloadError::Status(response.status().as_u16()));
    }
    if response.content_length().is_some_and(|declared| declared > limit) {
        return Err(DownloadError::TooLarge { limit });
    }
    if let Some(parent) = dest.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent).await.map_err(|_| DownloadError::Io)?;
    }
    let part = part_path(&dest);
    let written = stream_to_file(&mut response, &part, limit).await;
    match written {
        Ok(bytes) => {
            if tokio::fs::rename(&part, &dest).await.is_ok() {
                Ok(bytes)
            } else {
                // The rename failed: the finished download must not linger under the part name either.
                let _ = tokio::fs::remove_file(&part).await;
                Err(DownloadError::Io)
            }
        }
        Err(err) => {
            let _ = tokio::fs::remove_file(&part).await;
            Err(err)
        }
    }
}

/// Streams the body into `part`, refusing as soon as the running total passes `limit`.
async fn stream_to_file(
    response: &mut reqwest::Response,
    part: &Path,
    limit: u64,
) -> Result<u64, DownloadError> {
    let mut file = tokio::fs::File::create(part).await.map_err(|_| DownloadError::Io)?;
    let mut written: u64 = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| DownloadError::Transport)? {
        written = written.checked_add(chunk.len() as u64).ok_or(DownloadError::TooLarge { limit })?;
        if written > limit {
            return Err(DownloadError::TooLarge { limit });
        }
        file.write_all(&chunk).await.map_err(|_| DownloadError::Io)?;
    }
    file.flush().await.map_err(|_| DownloadError::Io)?;
    Ok(written)
}

/// The sibling path a download is written to until it completes.
fn part_path(dest: &Path) -> PathBuf {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

/// Best-effort removal of the partial file of `dest` (used when the timeout fired mid-transfer).
async fn remove_part(dest: &Path) {
    let _ = tokio::fs::remove_file(part_path(dest)).await;
}
