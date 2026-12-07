//! Mount point of the P4 HTTP services. Each service has one module with its router; this file merges them, and
//! `app.rs` merges this router into the guarded set.

mod appearance;
pub mod browser;
pub mod canvas;
pub mod capabilities;
mod docs;
pub mod mcp;
pub mod scaffold;
pub mod skills;

use axum::Router;

use crate::app::AppState;

/// Every P4 router, merged. Empty until the feature tasks add their handlers.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .merge(appearance::router())
        .merge(browser::router())
        .merge(canvas::router())
        .merge(capabilities::router())
        .merge(docs::router())
        .merge(mcp::router())
        .merge(scaffold::router())
        .merge(skills::router())
}
