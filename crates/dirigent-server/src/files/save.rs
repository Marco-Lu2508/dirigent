//! `FILES_SAVE`: atomic save of a text file with an expected-version check.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, read_range, read_text, save_text};
use dirigent_protocol::api::{ErrorCode, FilesSaveResponse};
use dirigent_protocol::routes;
use dirigent_types::{FileVersion, LineEnding};
use serde::Deserialize;

use super::{blocking, client_path, json_error, refuse};
use crate::app::AppState;
use crate::error::HttpError;

/// The UTF-8 byte order mark.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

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
    let p = path.clone();
    let result = blocking(move || write(&root, &p, &text, &expected, line_ending, overwrite)).await?;
    match result {
        Ok(version) => Ok(Json(FilesSaveResponse { version }).into_response()),
        Err(FilesError::Conflict { current }) => Ok(json_error(
            axum::http::StatusCode::CONFLICT,
            ErrorCode::Conflict,
            "file changed on disk",
            Some(&current),
        )),
        Err(err) => Err(refuse(ROUTE, &root_id, &raw, &err)),
    }
}

/// Resolves the expected version (the file's own version under `overwrite`), keeps its byte order mark and saves.
fn write(
    root: &WorkspaceRoot,
    path: &WorkspacePath,
    text: &str,
    expected: &FileVersion,
    line_ending: LineEnding,
    overwrite: bool,
) -> Result<FileVersion, FilesError> {
    let expected = if overwrite { read_text(root, path)?.version } else { expected.clone() };
    let bom = has_bom(root, path)?;
    save_text(root, path, text, &expected, line_ending, bom)
}

/// `true` when the file at `path` starts with the UTF-8 byte order mark. A missing file has none.
fn has_bom(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<bool, FilesError> {
    match read_range(root, path, 0, 3) {
        Ok(head) => Ok(head == BOM),
        Err(FilesError::NotFound) => Ok(false),
        Err(err) => Err(err),
    }
}
