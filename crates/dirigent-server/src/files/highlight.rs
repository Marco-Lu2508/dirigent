//! `FILES_HIGHLIGHT` (P2 ED4): highlight spans of a line range, for the browser's fallback path.
//!
//! The file is read through `dirigent_files::read_text` (confinement, size limit and typed errors of `FILES_OPEN`),
//! loaded into an editor buffer, and highlighted in chunks of at most `MAX_LINES_PER_CALL` lines.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_editor::buffer::Buffer;
use dirigent_editor::highlight::{HighlightCache, Language, MAX_LINES_PER_CALL};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, read_text};
use dirigent_protocol::api::{ErrorCode, FilesHighlightResponse};
use dirigent_protocol::routes;
use dirigent_types::editor::HighlightSpan;
use serde::Deserialize;

use super::{blocking, client_path, json_error, refuse, roots::resolve_root};
use crate::app::AppState;
use crate::error::HttpError;

/// Largest line range one request may ask for.
pub(crate) const MAX_RANGE_LINES: u32 = 2_000;

/// Body of `FILES_HIGHLIGHT`. `path` is a string so that a traversal gives 400 `InvalidPath`, as `FILES_OPEN` does.
#[derive(Debug, Deserialize)]
pub struct HighlightBody {
    /// Project identifier.
    root: String,
    /// File relative to the root.
    path: String,
    /// First line, zero-based.
    from_line: u32,
    /// Line after the last one, zero-based.
    to_line: u32,
}

/// `POST /api/v1/files/highlight`: the spans of lines `from_line..to_line` of a text file.
///
/// # Errors
///
/// 400 for an invalid path, a path outside the root, or a range with `from_line > to_line` or more than 2,000
/// lines; 404 for an unknown root or a missing file; 415 for a file that is not text; 413 above 10 MiB.
pub async fn handle(
    State(state): State<AppState>,
    Json(req): Json<HighlightBody>,
) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_HIGHLIGHT;
    if req.from_line > req.to_line || req.to_line - req.from_line > MAX_RANGE_LINES {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequest,
            "line range must be ordered and at most 2000 lines",
            None,
        ));
    }
    let root = resolve_root(&state, &req.root)?;
    let path = client_path(ROUTE, &req.root, &req.path)?;
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    let (from, to) = (req.from_line, req.to_line);
    match blocking(move || highlight_range(&root, &path, from, to)).await? {
        Ok(spans) => Ok(Json(FilesHighlightResponse { spans }).into_response()),
        Err(FilesError::NotText) => Ok(json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::BadRequest,
            "file is not text",
            None,
        )),
        Err(FilesError::TooLarge { .. }) => Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::BadRequest,
            "file is too large to highlight",
            None,
        )),
        Err(err) => Err(refuse(ROUTE, &root_id, &raw, &err)),
    }
}

/// Reads the file and highlights lines `from..to` with one cache, in chunks of at most `MAX_LINES_PER_CALL`.
fn highlight_range(
    root: &WorkspaceRoot,
    path: &WorkspacePath,
    from: u32,
    to: u32,
) -> Result<Vec<HighlightSpan>, FilesError> {
    let opened = read_text(root, path)?;
    let buf = Buffer::from_text(&opened.text);
    let lang = Language::from_path(path);
    let mut cache = HighlightCache::new();
    let mut spans = Vec::new();
    let mut start = from;
    while start < to {
        let end = to.min(start.saturating_add(MAX_LINES_PER_CALL));
        spans.extend(cache.highlight(&buf, lang, start..end));
        start = end;
    }
    Ok(spans)
}
