//! Reads of the repository: status, diffs, blobs, log and commit files. Filled by GIT19.

pub(super) fn router() -> axum::Router<crate::app::AppState> {
    axum::Router::new()
}
