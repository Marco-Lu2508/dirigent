//! Resolution of the `root` identifier of a files request to the canonical root of a registered project.

use std::sync::Arc;

use dirigent_files::WorkspaceRoot;
use dirigent_protocol::api::ErrorCode;

use crate::app::AppState;
use crate::error::HttpError;

/// Longest accepted project identifier, in bytes.
pub const MAX_ROOT_ID: usize = 64;

/// Resolves the `root` of a files request to the canonical root of its project.
///
/// The identifier is checked for shape first, so a malformed value never reaches the lookup.
///
/// # Errors
///
/// 400 when the identifier is empty, longer than [`MAX_ROOT_ID`] bytes, or holds a character other than ASCII
/// letters, digits, `_` and `-`; 404 when no registered project has that identifier. No message contains a path.
pub fn resolve_root(state: &AppState, id: &str) -> Result<Arc<WorkspaceRoot>, HttpError> {
    validate_id(id)?;
    state.files.get(id).ok_or_else(|| HttpError::new(ErrorCode::NotFound, "unknown project root"))
}

/// Creates the path index of project `id` on its registered root, with its change watcher, and starts the build in
/// the background. A project that has no registered root gets no index.
pub(crate) fn index_project(state: &AppState, id: &str) {
    if let Some(root) = state.files.get(id) {
        state.search.indexes.replace(id, &root);
    }
}

/// Drops the path index of project `id` and its watcher.
pub(crate) fn unindex_project(state: &AppState, id: &str) {
    state.search.indexes.remove(id);
}

/// Checks the shape of a project identifier: non-empty, at most [`MAX_ROOT_ID`] bytes, `[A-Za-z0-9_-]` only.
fn validate_id(id: &str) -> Result<(), HttpError> {
    let well_formed = !id.is_empty()
        && id.len() <= MAX_ROOT_ID
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if well_formed {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::BadRequest, "invalid project identifier"))
    }
}
