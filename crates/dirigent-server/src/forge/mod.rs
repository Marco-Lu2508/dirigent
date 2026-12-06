//! Forge integrations of the server (P4, PI11): the forge routes, the token set and the forge state. Polling (PI12)
//! and the MA-04 bridge (PI14) are added here later. Every route sits behind the session guard in `app::build_app`.

mod routes;
mod state;

pub use state::{ForgeState, SystemResolver};

pub(crate) use routes::router;
