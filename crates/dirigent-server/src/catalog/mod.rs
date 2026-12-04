//! The agent catalog inside the server: the service (entries, jobs, health), the agent directory sessions use, the
//! secret resolver and the catalog events.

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

use crate::app::AppState;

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
