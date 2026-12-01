//! The agent catalog inside the server: the service (entries, jobs, health), the agent directory sessions use, the
//! secret resolver and the catalog events.

pub mod directory;
pub mod events;
pub mod secrets;
pub mod service;

pub use directory::{AgentDirectory, CatalogDirectory, DirectoryError, FixedDirectory, PreparedAgent};
pub use service::{CatalogOptions, CatalogService};

use crate::app::AppState;

/// Starts the background health check of every catalog entry. Called once the router is built, so the server is
/// about to listen; it does nothing for an app without a catalog.
pub fn spawn_startup(state: &AppState) {
    if let Some(catalog) = &state.catalog {
        catalog.spawn_preflight();
    }
}
