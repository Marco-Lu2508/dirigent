//! `FILES_MARKDOWN` (P2 ED10): the sanitised HTML preview of one Markdown file.
//!
//! The file is read through `dirigent_files::read_text`, so the project-root confinement, the size limit and the typed
//! errors are those of `FILES_OPEN`. The HTML comes from `render_markdown`, which drops raw HTML and passes the rest
//! through an allow-list sanitiser; it is returned as is.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, read_text, render_markdown};
use dirigent_protocol::api::{ErrorCode, MarkdownPreview};
use dirigent_protocol::routes;
use serde::Deserialize;

use super::{blocking, client_path, json_error, refuse, roots::resolve_root};
use crate::app::AppState;
use crate::error::HttpError;

/// Body of `FILES_MARKDOWN`. `path` is a string so that a traversal gives 400 `InvalidPath`, as `FILES_OPEN` does.
#[derive(Debug, Deserialize)]
pub struct MarkdownBody {
    /// Project identifier.
    root: String,
    /// File relative to the root.
    path: String,
}

/// `POST /api/v1/files/markdown`: the sanitised HTML of a text or Markdown file.
///
/// # Errors
///
/// 400 for an invalid path or a path outside the root, 404 for an unknown root or a missing file, 415 for a file
/// that is not text, and 413 above the 10 MiB limit of `FILES_OPEN`.
pub async fn handle(
    State(state): State<AppState>,
    Json(req): Json<MarkdownBody>,
) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_MARKDOWN;
    let root = resolve_root(&state, &req.root)?;
    let path = client_path(ROUTE, &req.root, &req.path)?;
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    // Reading and rendering are CPU and disk work: both run on the blocking pool.
    let rendered =
        blocking(move || read_text(&root, &path).map(|opened| render_markdown(&opened.text))).await?;
    match rendered {
        Ok(html) => Ok(Json(MarkdownPreview { html }).into_response()),
        Err(FilesError::NotText) => Ok(json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::BadRequest,
            "file is not text",
            None,
        )),
        Err(FilesError::TooLarge { .. }) => Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::BadRequest,
            "file is too large to preview",
            None,
        )),
        Err(err) => Err(refuse(ROUTE, &root_id, &raw, &err)),
    }
}
