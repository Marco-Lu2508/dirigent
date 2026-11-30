//! The Dirigent server library: configuration, HTTP API and event hub. The binary lives in `main.rs`.
//! Implemented in tasks P0-T5 and P0-T7.

use axum::{Router, routing::get};

/// Builds the HTTP router. P0-T5 extends this with authentication, the commands and the event WebSocket.
pub fn router() -> Router {
    Router::new().route(dirigent_protocol::routes::HEALTH, get(|| async { "ok" }))
}
