//! Reading of text files for the editor: size guard, kind check, BOM and line-ending detection, and the file version.

use std::fs::{self, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

use dirigent_types::{FileKind, FileVersion, LineEnding, WorkspacePath};
use sha2::{Digest, Sha256};

use crate::error::FilesError;
use crate::kind::{SNIFF_LEN, TOO_LARGE_BYTES, kind_of};
use crate::root::WorkspaceRoot;

/// Longest range [`read_range`] returns in one call.
pub const MAX_RANGE_LEN: u64 = 1024 * 1024;

/// A text file as the editor opens it.
///
/// `text` uses `\n` line breaks whatever the file had; `line_ending` is the terminator the save restores and `bom`
/// tells whether the file starts with a UTF-8 byte order mark, which the save writes back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedText {
    /// The content with the byte order mark removed and every `\r\n` turned into `\n`.
    pub text: String,
    /// The version of the file on disk when it was read.
    pub version: FileVersion,
    /// The line terminator the file uses.
    pub line_ending: LineEnding,
    /// `true` when the file starts with the UTF-8 byte order mark.
    pub bom: bool,
}

/// The UTF-8 byte order mark.
pub(crate) const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Reads the text file at `path` under `root`.
///
/// The file is refused with [`FilesError::TooLarge`] above 10 MiB (checked before the content is read), with
/// [`FilesError::NotText`] when its kind is not `Text` or `Markdown` or its content is not UTF-8, and with
/// [`FilesError::NotAFile`] when the path is not a regular file. The version is the SHA-256 of the same bytes.
///
/// This function is blocking. The server runs it in `spawn_blocking` for files above 1 MiB.
///
/// # Errors
///
/// The errors above, plus those of [`WorkspaceRoot::resolve`] and I/O.
pub fn read_text(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<OpenedText, FilesError> {
    let full = root.resolve(path)?;
    let meta = fs::metadata(&full).map_err(|e| FilesError::from_io(&e))?;
    if !meta.is_file() {
        return Err(FilesError::NotAFile);
    }
    if meta.len() > TOO_LARGE_BYTES {
        return Err(FilesError::TooLarge { size: meta.len() });
    }
    let bytes = read_bounded(&full, TOO_LARGE_BYTES)?;
    let kind = kind_of(&full, &bytes[..bytes.len().min(SNIFF_LEN)], meta.len(), extension(&full));
    if !matches!(kind, FileKind::Text | FileKind::Markdown) {
        return Err(FilesError::NotText);
    }
    decode(&bytes, &meta)
}

/// Reads at most `limit` bytes of the file at `full`, and refuses with [`FilesError::TooLarge`] when there is more.
///
/// The size check on the metadata is only a fast path: the file may have grown since it was taken (an agent writes to it, a
/// link is swapped), and an unbounded `fs::read` would pull an arbitrarily large file into memory before any check could
/// refuse it. This function reads `limit + 1` bytes at most, so memory use is bounded whatever the file does.
pub fn read_bounded(full: &Path, limit: u64) -> Result<Vec<u8>, FilesError> {
    let mut bytes = Vec::new();
    fs::File::open(full)
        .and_then(|file| file.take(limit.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(|e| FilesError::from_io(&e))?;
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if len > limit {
        return Err(FilesError::TooLarge { size: len });
    }
    Ok(bytes)
}

/// Turns the bytes of a text file into an [`OpenedText`].
fn decode(bytes: &[u8], meta: &Metadata) -> Result<OpenedText, FilesError> {
    let bom = bytes.starts_with(&BOM);
    let body = if bom { &bytes[BOM.len()..] } else { bytes };
    let raw = std::str::from_utf8(body).map_err(|_| FilesError::NotText)?;
    let crlf = raw.matches("\r\n").count();
    let lf_only = raw.matches('\n').count() - crlf;
    let line_ending = if crlf > 0 && crlf > lf_only { LineEnding::Crlf } else { LineEnding::Lf };
    Ok(OpenedText { text: raw.replace("\r\n", "\n"), version: version_of(meta, bytes), line_ending, bom })
}

/// The version of a file with metadata `meta` and content `bytes`: size, modification time and SHA-256.
#[must_use]
pub(crate) fn version_of(meta: &Metadata, bytes: &[u8]) -> FileVersion {
    FileVersion {
        size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        modified_ms: modified_ms(meta),
        sha256_hex: sha256_hex(bytes),
    }
}

/// Modification time of `meta` in milliseconds since the Unix epoch; `0` when the platform gives none.
pub(crate) fn modified_ms(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// SHA-256 of `bytes` as lowercase hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// The extension of `path` without the dot, empty when there is none.
pub(crate) fn extension(path: &Path) -> &str {
    path.extension().and_then(|e| e.to_str()).unwrap_or("")
}

/// Reads up to `len` bytes of the regular file `path` under `root`, starting at byte `offset`.
///
/// `len` is capped at [`MAX_RANGE_LEN`]. An offset at or past the end gives an empty vector. Used by the preview and
/// chunk paths; it does not check the kind, so the caller decides what the bytes mean.
///
/// # Errors
///
/// Returns [`FilesError::NotAFile`] for a non-regular file, and the errors of [`WorkspaceRoot::resolve`] and I/O.
pub fn read_range(
    root: &WorkspaceRoot,
    path: &WorkspacePath,
    offset: u64,
    len: u64,
) -> Result<Vec<u8>, FilesError> {
    let full = root.resolve(path)?;
    let meta = fs::metadata(&full).map_err(|e| FilesError::from_io(&e))?;
    if !meta.is_file() {
        return Err(FilesError::NotAFile);
    }
    let len = len.min(MAX_RANGE_LEN);
    let mut file = fs::File::open(&full).map_err(|e| FilesError::from_io(&e))?;
    file.seek(SeekFrom::Start(offset)).map_err(|e| FilesError::from_io(&e))?;
    let mut buf = Vec::new();
    file.take(len).read_to_end(&mut buf).map_err(|e| FilesError::from_io(&e))?;
    Ok(buf)
}
