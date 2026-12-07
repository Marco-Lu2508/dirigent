//! Mount point of the P4 HTTP services. Each service has one module with its router; this file merges them, and
//! `app.rs` merges this router into the guarded set.

mod appearance;
mod backup;
pub mod browser;
pub mod canvas;
pub mod capabilities;
mod custom_css;
pub mod desktop;
mod desktop_input;
mod docs;
pub mod mcp;
pub mod scaffold;
pub mod skills;
mod update;
mod voice;
mod voice_realtime;
mod wallpapers;

use axum::Router;

use crate::app::AppState;

/// Every P4 router, merged. Empty until the feature tasks add their handlers.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .merge(appearance::router())
        .merge(backup::router())
        .merge(browser::router())
        .merge(canvas::router())
        .merge(capabilities::router())
        .merge(custom_css::router())
        .merge(desktop::router())
        .merge(desktop_input::router())
        .merge(docs::router())
        .merge(mcp::router())
        .merge(scaffold::router())
        .merge(skills::router())
        .merge(update::router())
        .merge(voice::router())
        .merge(voice_realtime::router())
        .merge(wallpapers::router())
}
