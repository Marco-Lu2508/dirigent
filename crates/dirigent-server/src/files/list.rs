//! `FILES_LIST`: the entries of one directory under a project root.

use axum::Json;
use axum::extract::State;
use dirigent_files::{WorkspacePath, list_dir};
use dirigent_protocol::api::{FilesListRequest, FilesListResponse};
use dirigent_protocol::routes;

use super::{blocking, client_path, refuse};
use crate::app::AppState;
use crate::error::HttpError;

/// The route name used in logs of refused requests.
const ROUTE: &str = routes::FILES_LIST;

/// `POST /api/v1/files/list`: sorted entries of the directory `path` of project `root`.
///
/// No ignore index is wired into the server yet, so every entry is reported with `ignored` set to `false`.
///
/// # Errors
///
/// 400 for an invalid identifier or path, 404 for an unknown root or missing directory, and the other mappings of
/// [`super::roots::http_error`].
pub async fn handle(
    State(state): State<AppState>,
    Json(req): Json<FilesListRequest>,
) -> Result<Json<FilesListResponse>, HttpError> {
    let root = super::roots::resolve_root(&state, &req.root)?;
    // An empty path would name the project root itself, which `WorkspacePath` cannot represent (see the report).
    let dir = client_path(ROUTE, &req.root, &req.path)?;
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    // Entries the index skipped (ignore rules, hidden names) are marked. Without an index nothing is marked.
    // The index is created lazily if the registration hook did not run; creating it starts no build.
    let index = state.search.indexes.get_or_create(&req.root, &root);
    let entries = blocking(move || list_dir(&root, &dir, &|p: &WorkspacePath| index.ignored(p)))
        .await?
        .map_err(|e| refuse(ROUTE, &root_id, &raw, &e))?;
    Ok(Json(FilesListResponse { entries }))
}
