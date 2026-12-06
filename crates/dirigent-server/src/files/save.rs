//! `FILES_SAVE`: atomic save of a text file with an expected-version check.

use std::sync::{Mutex, PoisonError};

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, read_range, read_text, save_text};
use dirigent_protocol::api::{ErrorCode, FilesSaveResponse};
use dirigent_protocol::routes;
use dirigent_types::{FileVersion, LineEnding};
use serde::Deserialize;

use super::{blocking, client_path, refuse};
use crate::app::AppState;
use crate::error::HttpError;

/// The UTF-8 byte order mark.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Serialises the version check and the write of every save in this process, so two saves with the same expected
/// version cannot both pass the check: the second one sees the first one's version and gets 409.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Body of `FILES_SAVE`. `path` is a string here: a `WorkspacePath` field would turn a traversal into a 422 from the
/// JSON extractor instead of the 400 `InvalidPath`.
#[derive(Debug, Deserialize)]
pub struct SaveBody {
    /// Project identifier.
    root: String,
    /// File relative to the root.
    path: String,
    /// The new text of the buffer.
    text: String,
    /// The version the client read.
    expected: FileVersion,
    /// Line terminator to write.
    line_ending: LineEnding,
    /// Write even when `expected` differs. Default `false`.
    #[serde(default)]
    overwrite: bool,
}

/// `POST /api/v1/files/save`: writes `text` when the file still has the `expected` version (or `overwrite` is set).
///
/// The byte order mark is kept from the file on disk. A stale version gives 409 with the current version in the body.
///
/// # Errors
///
/// 400 for an invalid path or outside-root target, 404 for a missing file that is not a create.
pub async fn handle(State(state): State<AppState>, Json(req): Json<SaveBody>) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_SAVE;
    let root = super::roots::resolve_root(&state, &req.root)?;
    let path = client_path(ROUTE, &req.root, &req.path)?;
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    let (text, expected, line_ending, overwrite) = (req.text, req.expected, req.line_ending, req.overwrite);
    let (p, id) = (path.clone(), root_id.clone());
    let result = blocking(move || write(&root, &id, &p, &text, &expected, line_ending, overwrite)).await?;
    match result {
        Ok(version) => Ok(Json(FilesSaveResponse { version }).into_response()),
        Err(FilesError::Conflict { current }) => Ok(conflict_response(&current)),
        Err(err) => Err(refuse(ROUTE, &root_id, &raw, &err)),
    }
}

/// The 409 body of a stale save: the code and the version on disk, nothing else (D10). The file contents are never
/// sent; the client reloads through `FILES_OPEN`.
fn conflict_response(current: &FileVersion) -> Response {
    let body = serde_json::json!({ "code": ErrorCode::Conflict, "current": current });
    (axum::http::StatusCode::CONFLICT, Json(body)).into_response()
}

/// Checks the expected version, keeps the byte order mark and saves. The check and the write run under [`SAVE_LOCK`],
/// so two saves with the same expected version cannot both win.
fn write(
    root: &WorkspaceRoot,
    root_id: &str,
    path: &WorkspacePath,
    text: &str,
    expected: &FileVersion,
    line_ending: LineEnding,
    overwrite: bool,
) -> Result<FileVersion, FilesError> {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let expected =
        if overwrite { overwrite_version(root, root_id, path, expected)? } else { expected.clone() };
    let bom = has_bom(root, path)?;
    save_text(root, path, text, &expected, line_ending, bom)
}

/// The version an overwrite saves over: the file's current version. Logs (relative path and project id only) when it
/// differs from the version the client expected. A file deleted meanwhile gives `NotFound` (404), as before.
fn overwrite_version(
    root: &WorkspaceRoot,
    root_id: &str,
    path: &WorkspacePath,
    expected: &FileVersion,
) -> Result<FileVersion, FilesError> {
    let on_disk = read_text(root, path)?.version;
    if on_disk != *expected {
        tracing::info!(target: "files", root = root_id, path = path.as_str(), "overwrite replaced a changed file");
    }
    Ok(on_disk)
}

/// `true` when the file at `path` starts with the UTF-8 byte order mark. A missing file has none.
fn has_bom(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<bool, FilesError> {
    match read_range(root, path, 0, 3) {
        Ok(head) => Ok(head == BOM),
        Err(FilesError::NotFound) => Ok(false),
        Err(err) => Err(err),
    }
}
