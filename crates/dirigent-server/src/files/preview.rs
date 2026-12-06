//! `FILES_PREVIEW` (P2 ED15): the bytes of an image or a PDF for inline display.
//!
//! The kind comes from `dirigent_files::kind_of` (magic bytes and extension), never from the query. SVG, HTML, text
//! and every other kind are refused with 415: they are downloaded, not previewed.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, kind_of, read_range};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_types::FileKind;

use super::download::{FileQuery, chunk_stream, file_len};
use super::headers::{CSP_PDF, CSP_SANDBOX, apply};
use super::{blocking, client_path, json_error, refuse, roots::resolve_root};
use crate::app::AppState;
use crate::error::HttpError;

/// Largest file a preview serves, in bytes (50 MiB). Larger files give 413.
pub(crate) const PREVIEW_CAP_BYTES: u64 = 50 * 1024 * 1024;

/// Bytes read from the start of the file for the kind decision (`kind_of` looks at up to 8 KiB).
const SNIFF_BYTES: u64 = 8 * 1024;

/// What the server learned about a file before serving it.
struct Looked {
    kind: FileKind,
    size: u64,
    ext: String,
}

/// `GET /api/v1/files/preview`: an image or PDF inline, with the content type decided by the server.
///
/// # Errors
///
/// 400 for an invalid root or path, 404 for an unknown root or missing file, 413 above 50 MiB, and 415 for any kind
/// other than an allowlisted image or a PDF.
pub async fn handle(
    State(state): State<AppState>,
    Query(q): Query<FileQuery>,
) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_PREVIEW;
    let root = resolve_root(&state, &q.root)?;
    let path = client_path(ROUTE, &q.root, &q.path)?;
    let (root_id, raw) = (q.root.clone(), q.path.clone());
    let looked = {
        let (root, path) = (Arc::clone(&root), path.clone());
        blocking(move || inspect(&root, &path)).await?.map_err(|err| refuse(ROUTE, &root_id, &raw, &err))?
    };
    if looked.size > PREVIEW_CAP_BYTES {
        return Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::BadRequest,
            "file is too large to preview",
            None,
        ));
    }
    let (content_type, csp) = match looked.kind {
        FileKind::Image => match image_type(&looked.ext.to_ascii_lowercase()) {
            Some(content_type) => (content_type, CSP_SANDBOX),
            None => return Ok(not_previewable()),
        },
        FileKind::Pdf => ("application/pdf", CSP_PDF),
        _ => return Ok(not_previewable()),
    };
    let mut resp = Body::from_stream(chunk_stream(root, path, looked.size)).into_response();
    apply(&mut resp, content_type, "inline", Some(csp), looked.size)?;
    Ok(resp)
}

/// The content type of an allowlisted raster image extension (lowercase), or `None`.
fn image_type(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

/// The 415 answer of every kind that is not previewed inline.
fn not_previewable() -> Response {
    json_error(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ErrorCode::BadRequest,
        "file cannot be previewed; download it instead",
        None,
    )
}

/// Reads the size and the head of the regular file at `path` and decides its kind.
fn inspect(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<Looked, FilesError> {
    let size = file_len(root, path)?;
    let full = root.resolve(path)?;
    let head = read_range(root, path, 0, SNIFF_BYTES)?;
    let ext = full.extension().and_then(|e| e.to_str()).unwrap_or("").to_owned();
    let kind = kind_of(&full, &head, size, &ext);
    Ok(Looked { kind, size, ext })
}
