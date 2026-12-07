//! Document preview routes (P5 PFP1, ADR 0004): `GET /api/v1/docs/{id}/preview` (JSON `DocPreview`) and
//! `GET /api/v1/docs/{id}/raw` (bytes with the sandboxed headers). `{id}` is the project root id and `path` (query) is
//! the file under it, as in the files service. Both sit in the guarded router, so the session check applies. Office
//! and PDF converters run only when `docs.converter_enabled` is set.

use std::path::{Path, PathBuf};

use axum::Json;
use axum::body::Body;
use axum::extract::{Path as PathParam, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use dirigent_docs::limits::MAX_INPUT;
use dirigent_docs::{DocsError, Tools, preview};
use dirigent_files::{FilesError, WorkspacePath};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_types::platform::DocPreview;

use crate::app::AppState;
use crate::error::HttpError;
use crate::files::download::FileQuery;
use crate::files::headers::{CSP_PDF, apply};
use crate::files::{blocking, client_path, json_error, refuse, roots::resolve_root};

/// Router of the document routes.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::DOC_PREVIEW, get(preview_handle))
        .route(routes::DOC_RAW, get(raw_handle))
}

/// `GET /api/v1/docs/{id}/preview`: the typed preview of an OOXML or PDF file.
///
/// # Errors
///
/// 400 for an invalid root or path, 404 for an unknown root or file, 413 above 50 MiB, 415 for an unsupported kind,
/// 400 when the document is malformed or unsafe, 503 when the converter is not available.
pub async fn preview_handle(
    State(state): State<AppState>,
    PathParam(id): PathParam<String>,
    Query(q): Query<FileQuery>,
) -> Result<Response, HttpError> {
    let full = locate(&state, &id, &q.path)?;
    let tools = converter_tools(&state);
    let ext = extension(&q.path);
    let result = blocking(move || -> Result<DocPreview, DocsError> {
        let data = read_capped(&full)?;
        preview(&data, &ext, &tools)
    })
    .await?;
    match result {
        Ok(doc) => Ok(Json(doc).into_response()),
        Err(err) => Ok(docs_error(&err)),
    }
}

/// `GET /api/v1/docs/{id}/raw`: the file bytes. A PDF is served with `Content-Security-Policy: sandbox`.
///
/// # Errors
///
/// The same location errors as [`preview_handle`], and 413 above 50 MiB.
pub async fn raw_handle(
    State(state): State<AppState>,
    PathParam(id): PathParam<String>,
    Query(q): Query<FileQuery>,
) -> Result<Response, HttpError> {
    let full = locate(&state, &id, &q.path)?;
    let data = blocking(move || read_capped(&full)).await?;
    let data = match data {
        Ok(data) => data,
        Err(err) => return Ok(docs_error(&err)),
    };
    let ext = extension(&q.path);
    let (content_type, csp) =
        if ext == "pdf" { ("application/pdf", Some(CSP_PDF)) } else { ("application/octet-stream", None) };
    let len = u64::try_from(data.len()).unwrap_or(u64::MAX);
    let mut resp = Response::new(Body::from(data));
    apply(&mut resp, content_type, "inline", csp, len)?;
    Ok(resp)
}

/// Resolves `root_id` and `raw_path` to a canonical regular file under the root, refusing symbolic links.
fn locate(state: &AppState, root_id: &str, raw_path: &str) -> Result<PathBuf, HttpError> {
    const ROUTE: &str = routes::DOC_PREVIEW;
    let root = resolve_root(state, root_id)?;
    let path: WorkspacePath = client_path(ROUTE, root_id, raw_path)?;
    let full = root.resolve(&path).map_err(|err| refuse(ROUTE, root_id, raw_path, &err))?;
    let meta = std::fs::symlink_metadata(&full).map_err(|err| {
        let mapped = match err.kind() {
            std::io::ErrorKind::NotFound => FilesError::NotFound,
            kind => FilesError::Io(kind),
        };
        refuse(ROUTE, root_id, raw_path, &mapped)
    })?;
    if meta.file_type().is_symlink() {
        return Err(refuse(ROUTE, root_id, raw_path, &FilesError::PathEscapesRoot));
    }
    if !meta.is_file() {
        return Err(refuse(ROUTE, root_id, raw_path, &FilesError::NotAFile));
    }
    Ok(full)
}

/// The lowercase extension of `path`, or an empty string.
fn extension(path: &str) -> String {
    Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Reads the file at `full`, refusing anything above the input cap while reading.
fn read_capped(full: &Path) -> Result<Vec<u8>, DocsError> {
    dirigent_files::read_bounded(full, MAX_INPUT).map_err(|err| match err {
        FilesError::TooLarge { .. } => DocsError::TooLarge,
        FilesError::NotFound => DocsError::Io(std::io::ErrorKind::NotFound),
        _ => DocsError::Io(std::io::ErrorKind::Other),
    })
}

/// The converters for this request: none unless `docs.converter_enabled` is set in the settings.
fn converter_tools(state: &AppState) -> Tools {
    if !state.settings.get().docs.converter_enabled {
        return Tools::none();
    }
    Tools::from_path(std::env::var_os("PATH").as_deref())
}

/// Maps a document error to a JSON response with a fixed message. No message carries a path or the file's bytes.
fn docs_error(err: &DocsError) -> Response {
    match err {
        DocsError::TooLarge => {
            json_error(StatusCode::PAYLOAD_TOO_LARGE, ErrorCode::BadRequest, "document is too large", None)
        }
        DocsError::Unsupported => json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::Unsupported,
            "document kind is not supported",
            None,
        ),
        DocsError::Unavailable => json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Unsupported,
            "converter is not available",
            None,
        ),
        DocsError::Io(_) => HttpError::internal().into_response(),
        _ => json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::BadRequest,
            "document is malformed or refused",
            None,
        ),
    }
}
