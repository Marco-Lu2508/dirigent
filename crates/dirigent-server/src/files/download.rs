//! `FILES_DOWNLOAD` (P2 ED15): the bytes of one file as an attachment with a sanitised ASCII name.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, read_range};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use serde::Deserialize;

use super::headers::apply;
use super::{blocking, client_path, json_error, refuse, roots::resolve_root};
use crate::app::AppState;
use crate::error::HttpError;

/// Bytes read per chunk when a file is streamed.
pub(crate) const CHUNK_BYTES: u64 = 64 * 1024;

/// Largest file a download streams, in bytes (1 GiB).
pub(crate) const DOWNLOAD_CAP_BYTES: u64 = 1024 * 1024 * 1024;

/// Longest download name, in bytes. The name is ASCII after sanitising, so bytes equal characters.
pub(crate) const MAX_NAME_BYTES: usize = 200;

/// Query of the preview and download routes: `?root=&path=`. Both are optional on the wire so that a missing value
/// gives the same 400 as a bad one. No other parameter is read: the content type is never taken from the query.
#[derive(Debug, Deserialize)]
pub struct FileQuery {
    /// Project identifier.
    #[serde(default)]
    pub root: String,
    /// File relative to the root.
    #[serde(default)]
    pub path: String,
}

/// `GET /api/v1/files/download`: the file as `attachment`, `application/octet-stream`, `nosniff`.
///
/// # Errors
///
/// 400 for an invalid root or path, 404 for an unknown root or missing file, 400 for a directory. A file above
/// 1 GiB gives 413.
pub async fn handle(
    State(state): State<AppState>,
    Query(q): Query<FileQuery>,
) -> Result<Response, HttpError> {
    const ROUTE: &str = routes::FILES_DOWNLOAD;
    let root = resolve_root(&state, &q.root)?;
    let path = client_path(ROUTE, &q.root, &q.path)?;
    let (root_id, raw) = (q.root.clone(), q.path.clone());
    let name = sanitise_name(path.as_str().rsplit('/').next().unwrap_or_default());
    let len = {
        let (root, path) = (Arc::clone(&root), path.clone());
        blocking(move || file_len(&root, &path)).await?.map_err(|err| refuse(ROUTE, &root_id, &raw, &err))?
    };
    if len > DOWNLOAD_CAP_BYTES {
        return Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::BadRequest,
            "file is too large to download",
            None,
        ));
    }
    let disposition = format!("attachment; filename=\"{name}\"");
    let mut resp = Body::from_stream(chunk_stream(root, path, len)).into_response();
    apply(&mut resp, "application/octet-stream", &disposition, None, len)?;
    Ok(resp)
}

/// The length of the regular file at `path`.
///
/// # Errors
///
/// [`FilesError::NotAFile`] for a non-regular file, and the errors of [`WorkspaceRoot::resolve`] and I/O.
pub(crate) fn file_len(root: &WorkspaceRoot, path: &WorkspacePath) -> Result<u64, FilesError> {
    let full = root.resolve(path)?;
    let meta = std::fs::metadata(&full).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FilesError::NotFound,
        kind => FilesError::Io(kind),
    })?;
    if meta.is_file() { Ok(meta.len()) } else { Err(FilesError::NotAFile) }
}

/// Streams `len` bytes of the file at `path` in chunks of [`CHUNK_BYTES`], each read on the blocking pool. A file that
/// shrinks while it is streamed ends early; a read error ends the stream with an error that carries no path.
pub(crate) fn chunk_stream(
    root: Arc<WorkspaceRoot>,
    path: WorkspacePath,
    len: u64,
) -> impl futures::Stream<Item = Result<Vec<u8>, std::io::Error>> + Send + 'static {
    let state = Chunks { root, path, offset: 0, end: len };
    futures::stream::unfold(state, |mut st| async move {
        if st.offset >= st.end {
            return None;
        }
        let want = (st.end - st.offset).min(CHUNK_BYTES);
        let (root, path, offset) = (Arc::clone(&st.root), st.path.clone(), st.offset);
        match blocking(move || read_range(&root, &path, offset, want)).await {
            Ok(Ok(bytes)) if !bytes.is_empty() => {
                st.offset += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                Some((Ok(bytes), st))
            }
            Ok(Ok(_)) => None,
            _ => {
                st.end = st.offset;
                Some((Err(std::io::Error::other("file read failed")), st))
            }
        }
    })
}

/// The state of [`chunk_stream`]: the file and the byte range still to send.
struct Chunks {
    root: Arc<WorkspaceRoot>,
    path: WorkspacePath,
    offset: u64,
    end: u64,
}

/// Turns a file name into the attachment name: every character outside `[A-Za-z0-9._ -]` becomes `_`, and the name
/// is cut to [`MAX_NAME_BYTES`] bytes with its extension kept.
#[must_use]
pub fn sanitise_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ' ' | '-') { c } else { '_' })
        .collect();
    if clean.len() <= MAX_NAME_BYTES {
        return clean;
    }
    let (stem, ext) = match clean.rfind('.') {
        Some(dot) if dot > 0 && clean.len() - dot < MAX_NAME_BYTES => {
            (clean[..dot].to_owned(), clean[dot..].to_owned())
        }
        _ => (clean.clone(), String::new()),
    };
    let mut out = stem;
    out.truncate(MAX_NAME_BYTES - ext.len());
    out.push_str(&ext);
    out
}
