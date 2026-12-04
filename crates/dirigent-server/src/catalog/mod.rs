//! The agent catalog inside the server: the service (entries, jobs, health), the agent directory sessions use, the
//! secret resolver and the catalog events.

pub mod api_agents;
pub mod api_catalog;
pub mod api_jobs;
mod api_auth;
mod api_logins;
mod api_sandbox;
mod auth;
pub mod directory;
pub mod events;
mod logins;
pub mod sandbox;
pub mod secrets;
pub mod service;

pub use directory::{AgentDirectory, CatalogDirectory, DirectoryError, FixedDirectory, PreparedAgent};
pub use sandbox::{EngineFactory, SandboxHub, SandboxRuntime};
pub use service::{CatalogOptions, CatalogService};

use axum::Router;
use axum::routing::post;
use dirigent_protocol::routes;

use crate::app::AppState;

/// The catalog routes of the guarded router: `catalog/*`, `agents/*` (without sign-in) and `jobs/*`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::CATALOG_LIST, post(api_catalog::list))
        .route(routes::CATALOG_REFRESH, post(api_catalog::refresh))
        .route(routes::CATALOG_REGISTRY, post(api_catalog::registry))
        .route(routes::AGENTS_VALIDATE, post(api_agents::validate))
        .route(routes::AGENTS_ADD, post(api_agents::add))
        .route(routes::AGENTS_UPDATE, post(api_agents::update))
        .route(routes::AGENTS_REMOVE, post(api_agents::remove))
        .route(routes::AGENTS_INSTALL, post(api_agents::install))
        .route(routes::AGENTS_UNINSTALL, post(api_agents::uninstall))
        .route(routes::AGENTS_PIN, post(api_agents::pin))
        .route(routes::AGENTS_UPDATES, post(api_agents::updates))
        .route(routes::AGENTS_PREFLIGHT, post(api_agents::preflight))
        .route(routes::JOBS_LIST, post(api_jobs::list))
        .route(routes::JOBS_CANCEL, post(api_jobs::cancel))
/// The catalog's HTTP routes.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new().merge(api_auth::router()).merge(api_logins::router()).merge(api_sandbox::router())
}

/// Starts the background health check of every catalog entry. Called once the router is built, so the server is
/// about to listen; it does nothing for an app without a catalog.
pub fn spawn_startup(state: &AppState) {
    if let Some(catalog) = &state.catalog {
        catalog.spawn_preflight();
    }
}
