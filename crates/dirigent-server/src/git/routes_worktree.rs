//! Linked worktrees: list, add, open as a project and remove. Filled by GIT22.

pub(super) fn router() -> axum::Router<crate::app::AppState> {
    axum::Router::new()
}
