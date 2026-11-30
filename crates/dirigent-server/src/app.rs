//! Application state and router assembly. Tests build the same app as `main.rs` through [`build_app`].

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};
use dirigent_drivers::AgentDriver;
use dirigent_protocol::routes;
use dirigent_store::Store;

use crate::auth::PairLimiter;
use crate::config::ServerConfig;
use crate::guard::require_session;
use crate::hub::EventHub;
use crate::sessions::SessionManager;

/// Shared state of the server, cloned into every handler and middleware.
#[derive(Clone)]
pub struct AppState {
    /// Runtime configuration.
    pub config: Arc<ServerConfig>,
    /// Durable state.
    pub store: Arc<Store>,
    /// Event sequence, replay and live fan-out.
    pub hub: Arc<EventHub>,
    /// Owner of every live session.
    pub sessions: Arc<SessionManager>,
    /// Pairing rate limiter.
    pub pair_limiter: Arc<PairLimiter>,
}

impl AppState {
    /// Assembles the state from its parts. Session-facing drivers are given once, here.
    #[must_use]
    pub fn new(config: ServerConfig, store: Store, agents: Vec<Arc<dyn AgentDriver>>) -> Self {
        // Sessions left busy by a previous process cannot continue; mark them failed before serving anything.
        // A failure here is logged, not fatal: the server still starts and the affected sessions stay visible.
        if let Err(err) = crate::startup::recover_sessions(&store) {
            tracing::error!(error = %err, "could not recover sessions after restart");
        }
        let store = Arc::new(store);
        let hub = Arc::new(EventHub::new());
        let sessions = Arc::new(SessionManager::new(
            agents,
            Arc::clone(&store),
            Arc::clone(&hub),
            config.default_cwd.clone(),
        ));
        Self {
            config: Arc::new(config),
            store,
            hub,
            sessions,
            pair_limiter: Arc::new(PairLimiter::default()),
        }
    }
}

/// Builds the HTTP router. Every `/api/v1` route except pairing goes through [`require_session`].
pub fn build_app(state: AppState) -> Router {
    let guarded = Router::new()
        .route(routes::LOGOUT, post(crate::api::logout))
        .route(routes::BOOTSTRAP, post(crate::api::bootstrap))
        .route(routes::LIST_AGENTS, post(crate::api::list_agents))
        .route(routes::LIST_SESSIONS, post(crate::api::list_sessions))
        .route(routes::CREATE_SESSION, post(crate::api::create_session))
        .route(routes::GET_TRANSCRIPT, post(crate::api::get_transcript))
        .route(routes::PROMPT, post(crate::api::prompt))
        .route(routes::CANCEL, post(crate::api::cancel))
        .route(routes::ANSWER_PERMISSION, post(crate::api::answer_permission))
        .route(routes::RENAME_SESSION, post(crate::api::rename_session))
        .route(routes::CLOSE_SESSION, post(crate::api::close_session))
        .route(routes::HIGHLIGHT, post(crate::highlight::handle))
        .route(routes::EVENTS, get(crate::ws::upgrade))
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), require_session));

    // Anything that is not an API route is the embedded browser UI (with SPA fallback for client-side routes).
    let router = Router::new()
        .route(routes::HEALTH, get(|| async { "ok" }))
        .route(routes::PAIR, post(crate::api::pair))
        .merge(guarded)
        .fallback(crate::assets::serve_ui)
        .with_state(state);
    crate::security::apply(router)
}
