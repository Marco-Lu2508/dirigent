//! Atomic save of a text file with an expected-version check (D10).

use std::fs;

use dirigent_types::{FileVersion, LineEnding, WorkspacePath};

use crate::atomic::replace_file;
use crate::error::FilesError;
use crate::read::{BOM, modified_ms, sha256_hex, version_of};
use crate::root::WorkspaceRoot;

/// SHA-256 of the empty content, the expected hash of a file that is about to be created.
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Saves `text` to the file at `path` under `root`, if the file still has the `expected` version.
///
/// The text uses `\n` line breaks; they are written as `line_ending`. When `bom` is `true` the UTF-8 byte order mark
/// is written first. The target is resolved through the root, so a symlink inside the root is followed to its real
/// file and the link itself is kept, and a symlink whose target lies outside is refused. A file that does not exist
/// is created when `expected` is the empty version (size 0, hash of `""`).
///
/// # Errors
///
/// * [`FilesError::Conflict`] with the current version when the file on disk differs from `expected` in size,
///   modification time or content. Nothing is written.
/// * [`FilesError::NotFound`] when the file is missing and `expected` is not the empty version.
/// * [`FilesError::PathEscapesRoot`] for a target that lies outside the root.
/// * [`FilesError::Io`] for any other failure; the original file is left intact and no temp file remains.
pub fn save_text(
    root: &WorkspaceRoot,
    path: &WorkspacePath,
    text: &str,
    expected: &FileVersion,
    line_ending: LineEnding,
    bom: bool,
) -> Result<FileVersion, FilesError> {
    let target = root.resolve(path)?;
    let current = current_version(&target, expected)?;
    if let Some((meta, version)) = &current {
        if version != expected {
            return Err(FilesError::Conflict { current: version.clone() });
        }
        let bytes = encode(text, line_ending, bom);
        replace_file(&target, &bytes, Some(meta)).map_err(|e| FilesError::from_io(&e))?;
    } else {
        let bytes = encode(text, line_ending, bom);
        replace_file(&target, &bytes, None).map_err(|e| FilesError::from_io(&e))?;
    }
    let meta = fs::metadata(&target).map_err(|e| FilesError::from_io(&e))?;
    Ok(version_of(&meta, &encode(text, line_ending, bom)))
}

/// The metadata and version of the file at `target`, or `None` when it does not exist yet.
///
/// A missing file is accepted only when `expected` is the empty version, which is a create; otherwise it is
/// `NotFound`. A directory or unreadable file gives `Io`.
fn current_version(
    target: &std::path::Path,
    expected: &FileVersion,
) -> Result<Option<(fs::Metadata, FileVersion)>, FilesError> {
    match fs::metadata(target) {
        Ok(meta) => {
            let bytes = fs::read(target).map_err(|e| FilesError::from_io(&e))?;
            let version = FileVersion {
                size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                modified_ms: modified_ms(&meta),
                sha256_hex: sha256_hex(&bytes),
            };
            Ok(Some((meta, version)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if expected.size == 0 && expected.sha256_hex == EMPTY_SHA256 {
                Ok(None)
            } else {
                Err(FilesError::NotFound)
            }
        }
        Err(err) => Err(FilesError::Io(err.kind())),
    }
}

/// Encodes the buffer text for the disk: line terminators, then the byte order mark when `bom` is set.
fn encode(text: &str, line_ending: LineEnding, bom: bool) -> Vec<u8> {
    let body = match line_ending {
        LineEnding::Lf => text.to_owned(),
        LineEnding::Crlf => text.replace('\n', "\r\n"),
    };
    let mut out = Vec::with_capacity(body.len() + BOM.len());
    if bom {
        out.extend_from_slice(&BOM);
    }
    out.extend_from_slice(body.as_bytes());
    out
}
