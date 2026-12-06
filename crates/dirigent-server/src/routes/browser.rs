//! Mount point of the browser routes (P4). The handlers live in `crate::browser::routes`.

use axum::Router;

use crate::app::AppState;

/// The browser routes, owned by `crate::browser::routes`.
pub(crate) fn router() -> Router<AppState> {
    crate::browser::routes::router()
}
