//! Commit-message generation with the commit-message agent: start and cancel. Filled by GIT24.

pub(super) fn router() -> axum::Router<crate::app::AppState> {
    axum::Router::new()
}
