//! `FILES_OPEN` and `FILES_STAT`: the text of one file for the editor, and its version.

use std::fmt::Write as _;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, read_bounded, read_text};
use dirigent_protocol::api::{ErrorCode, FilesOpenResponse};
use dirigent_protocol::routes;
use dirigent_types::{EditorSnapshot, FileVersion};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{blocking, client_path, json_error, refuse};
use crate::app::AppState;
use crate::error::HttpError;

/// Largest file the editor opens, in bytes (D9).
const MAX_OPEN_BYTES: u64 = 10 * 1024 * 1024;

/// Body of `FILES_OPEN` and `FILES_STAT`. Same JSON as `FilesPathRequest`, but `path` is a string so that a
/// traversal gives 400 `InvalidPath` rather than the extractor's 422.
#[derive(Debug, Deserialize)]
pub struct PathBody {
    /// Project identifier.
    root: String,
    /// File relative to the root.
    path: String,
}

/// `POST /api/v1/files/open`: the snapshot and text of a text file. A file that is not text gives 415; a file above
/// 10 MiB gives 413.
///
/// # Errors
///
/// 400 for an invalid path or outside-root target, 404 for a missing file.
pub async fn handle(State(state): State<AppState>, Json(req): Json<PathBody>) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_OPEN;
    let root = super::roots::resolve_root(&state, &req.root)?;
    let path = client_path(ROUTE, &req.root, &req.path)?;
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    let opened = blocking(move || read_text(&root, &path)).await?;
    match opened {
        Ok(opened) => {
            let snapshot = EditorSnapshot {
                text_lines: u32::try_from(opened.text.matches('\n').count() + 1).unwrap_or(u32::MAX),
                version: opened.version,
                line_ending: opened.line_ending,
                bom: opened.bom,
            };
            Ok(Json(FilesOpenResponse { snapshot, text: opened.text }).into_response())
        }
        Err(FilesError::NotText) => Ok(json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::BadRequest,
            "file is not text",
            None,
        )),
        Err(FilesError::TooLarge { .. }) => Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::BadRequest,
            "file is too large to open",
            None,
        )),
        Err(err) => Err(refuse(ROUTE, &root_id, &raw, &err)),
    }
}

/// `POST /api/v1/files/stat`: the version of a regular file (size, modification time and SHA-256 of its content).
///
/// # Errors
///
/// 400 for an invalid path, 404 for a missing file, 400 for a directory, and 413 above 10 MiB.
pub async fn stat(State(state): State<AppState>, Json(req): Json<PathBody>) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_STAT;
    let root = super::roots::resolve_root(&state, &req.root)?;
    let path = client_path(ROUTE, &req.root, &req.path)?;
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    match blocking(move || stat_version(&root, &path)).await? {
        Ok(version) => Ok(Json(version).into_response()),
        Err(FilesError::TooLarge { .. }) => Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::BadRequest,
            "file is too large to stat",
            None,
        )),
        Err(err) => Err(refuse(ROUTE, &root_id, &raw, &err)),
    }
}

/// The version of the regular file at `path`, hashed the same way as `dirigent_files::read_text`.
fn stat_version(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<FileVersion, FilesError> {
    let full = root.resolve(path)?;
    let meta = std::fs::metadata(&full).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FilesError::NotFound,
        kind => FilesError::Io(kind),
    })?;
    if !meta.is_file() {
        return Err(FilesError::NotAFile);
    }
    let bytes = read_bounded(&full, MAX_OPEN_BYTES)?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0);
    let mut sha256_hex = String::with_capacity(64);
    for b in Sha256::digest(&bytes) {
        let _ = write!(sha256_hex, "{b:02x}");
    }
    Ok(FileVersion { size: u64::try_from(bytes.len()).unwrap_or(u64::MAX), modified_ms, sha256_hex })
}
