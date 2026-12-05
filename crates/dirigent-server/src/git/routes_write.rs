//! Writes of the repository: init, stage, unstage, hunks, discard, commit, reset, ignore. Filled by GIT20.

pub(super) fn router() -> axum::Router<crate::app::AppState> {
    axum::Router::new()
}
