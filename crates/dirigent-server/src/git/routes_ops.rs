//! Operations: merge, rebase, abort, continue and conflict resolution. Filled by GIT23.

pub(super) fn router() -> axum::Router<crate::app::AppState> {
    axum::Router::new()
}
