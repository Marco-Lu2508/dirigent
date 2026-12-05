//! Branches and stashes: list, create, checkout, delete and the stash routes. Filled by GIT21.

pub(super) fn router() -> axum::Router<crate::app::AppState> {
    axum::Router::new()
}
