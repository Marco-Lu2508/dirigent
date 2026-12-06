//! `FILES_OFFICE` (P2 ED17): the preview of an Office document. With no converter configured the preview is empty and
//! carries a fixed note, so the UI offers a download (D11, R5).

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_files::{FilesError, WorkspaceRoot, kind_of};
use dirigent_protocol::api::{ErrorCode, FilesPathRequest, OfficePreview};
use dirigent_protocol::routes;
use dirigent_types::{FileKind, WorkspacePath};

use super::converter::{self, FAILED_NOTE};
use super::{refuse, roots::resolve_root};
use crate::app::AppState;
use crate::error::HttpError;

/// The fixed note of a server without a configured converter (the UI shows it as is).
pub const NO_CONVERTER_NOTE: &str = "No Office converter is configured; download the file to open it.";

/// Bytes read from the start of the file for the kind decision.
const SNIFF_BYTES: u64 = 8 * 1024;

/// The file as the converter will see it: its resolved location, its kind and its extension.
struct Located {
    source: PathBuf,
    kind: FileKind,
    ext: String,
}

/// The route of this module: `POST /api/v1/files/office`.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::FILES_OFFICE, post(office))
}

/// `POST /api/v1/files/office`: converts an Office document with the operator's converter, or explains why not.
///
/// # Errors
///
/// The root and path errors of the files service; `BadRequest` when the file is not an Office document. A failed
/// conversion is not an error: it answers with [`FAILED_NOTE`] and empty output.
pub async fn office(
    State(state): State<AppState>,
    Json(req): Json<FilesPathRequest>,
) -> Result<Json<OfficePreview>, HttpError> {
    let root = resolve_root(&state, &req.root)?;
    let rel = req.path.as_str().to_owned();
    let located = locate_blocking(root, req.path.clone())
        .await
        .map_err(|err| refuse("files/office", &req.root, &rel, &err))?;
    if located.kind != FileKind::Office {
        return Err(HttpError::new(ErrorCode::BadRequest, "file is not an Office document"));
    }
    let Some(converter) = state.settings.get().files.office_converter.clone() else {
        return Ok(Json(preview(String::new(), NO_CONVERTER_NOTE.to_owned(), FileKind::Office)));
    };
    match converter::convert(Path::new(&converter), &located.source, &located.ext).await {
        Ok(html) => Ok(Json(preview(html, String::new(), FileKind::Office))),
        Err(_) => Ok(Json(preview(String::new(), FAILED_NOTE.to_owned(), FileKind::Office))),
    }
}

/// Builds a response; the converter note is fixed text, never a path or output.
fn preview(html_or_text: String, note: String, kind: FileKind) -> OfficePreview {
    OfficePreview { kind, html_or_text, note }
}

/// Runs [`locate`] on the blocking pool; file system calls must not stall the async runtime.
async fn locate_blocking(
    root: std::sync::Arc<WorkspaceRoot>,
    path: WorkspacePath,
) -> Result<Located, FilesError> {
    tokio::task::spawn_blocking(move || locate(&root, &path))
        .await
        .unwrap_or(Err(FilesError::Io(std::io::ErrorKind::Other)))
}

/// Resolves the path under the root, reads the head of the file and decides its kind.
fn locate(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<Located, FilesError> {
    let source = root.resolve(path)?;
    let meta = std::fs::metadata(&source).map_err(|e| io_error(&e))?;
    if !meta.is_file() {
        return Err(FilesError::NotAFile);
    }
    let mut head = Vec::new();
    File::open(&source)
        .and_then(|file| file.take(SNIFF_BYTES).read_to_end(&mut head))
        .map_err(|e| io_error(&e))?;
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("").to_owned();
    let kind = kind_of(&source, &head, meta.len(), &ext);
    Ok(Located { source, kind, ext })
}

/// Maps an I/O error to the files error of its kind; only the kind is kept.
fn io_error(err: &std::io::Error) -> FilesError {
    match err.kind() {
        std::io::ErrorKind::NotFound => FilesError::NotFound,
        kind => FilesError::Io(kind),
    }
}
