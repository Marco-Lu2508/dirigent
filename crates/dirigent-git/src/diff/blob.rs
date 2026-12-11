//! Blob reads: one file at one version, classified as text, image or binary.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use dirigent_types::git::{BlobContent, BlobRev};

use crate::error::GitError;
use crate::paths::{check_rel_path, check_rev};
use crate::repo::{Repo, confined_regular_file, read_spec};

/// Largest blob shown as text, in bytes.
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
/// Bytes at the start of a blob searched for NUL, the sign of binary content.
const NUL_WINDOW: usize = 8 * 1024;

/// Media type of a supported image, decided by its magic bytes and never by the file name.
fn image_mime(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("image/webp")
    } else {
        None
    }
}

/// Classifies a blob. `data` is empty when `size` is over `max`: such a blob is binary with its size only.
fn classify(path: &str, size: u64, data: &[u8], max: usize) -> BlobContent {
    let mut out = BlobContent {
        path: path.to_string(),
        size,
        binary: true,
        truncated: false,
        text: None,
        image_base64: None,
        mime: None,
    };
    if size > max as u64 {
        return out;
    }
    if let Some(mime) = image_mime(data) {
        out.image_base64 = Some(STANDARD.encode(data));
        out.mime = Some(mime.to_string());
        return out;
    }
    let window = &data[..data.len().min(NUL_WINDOW)];
    if data.len() <= MAX_TEXT_BYTES
        && !window.contains(&0)
        && let Ok(text) = std::str::from_utf8(data)
    {
        out.binary = false;
        out.text = Some(text.to_string());
    }
    out
}

/// Reads a work-tree file. A symlink, a directory or any other non-regular file is `InvalidInput`, and so is
/// a path whose canonical target leaves the repository (an intermediate symlink pointing outside the root is
/// refused by [`confined_regular_file`], not just read through).
fn work_tree(repo: &Repo, path: &str, max: usize) -> Result<BlobContent, GitError> {
    let full = confined_regular_file(repo.root(), path)?;
    let meta = std::fs::metadata(&full)?;
    if meta.len() > max as u64 {
        return Ok(classify(path, meta.len(), &[], max));
    }
    let data = std::fs::read(&full)?;
    Ok(classify(path, data.len() as u64, &data, max))
}

impl Repo {
    /// Reads `path` at `rev`, classified as text, image or binary. `max` is the largest size whose content is read.
    ///
    /// Text needs valid UTF-8, no NUL in the first 8 KiB and at most 2 MiB. A PNG, JPEG, GIF or WebP up to `max`
    /// comes back as base64 with its media type. Anything else, or anything over `max`, is `binary` with its size.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path, revision, a stage outside 1 to 3, or a work-tree entry that
    /// is not a regular file; process errors of `git show` and `git cat-file`.
    pub async fn blob(&self, rev: &BlobRev, path: &str, max: usize) -> Result<BlobContent, GitError> {
        check_rel_path(path)?;
        let spec = match rev {
            BlobRev::WorkTree => return work_tree(self, path, max),
            BlobRev::Index => format!(":0:{path}"),
            BlobRev::Head => format!("HEAD:{path}"),
            BlobRev::Rev { rev } => {
                check_rev(rev)?;
                format!("{rev}:{path}")
            }
            BlobRev::Stage { stage } => {
                if !(1..=3).contains(stage) {
                    return Err(GitError::InvalidInput("stage must be 1, 2 or 3".into()));
                }
                format!(":{stage}:{path}")
            }
        };
        let size_text = self.out(&["cat-file", "-s", spec.as_str()], read_spec(&self.runner)).await?;
        let size: u64 = String::from_utf8_lossy(&size_text.stdout)
            .trim()
            .parse()
            .map_err(|_| GitError::Unsupported("unreadable blob size".into()))?;
        if size > max as u64 {
            return Ok(classify(path, size, &[], max));
        }
        let raw = self.out(&["show", "--no-textconv", spec.as_str()], read_spec(&self.runner)).await?;
        Ok(classify(path, raw.stdout.len() as u64, &raw.stdout, max))
    }
}
