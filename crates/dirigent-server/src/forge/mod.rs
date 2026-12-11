//! Forge integrations of the server (P4, PI11): the forge routes, the token set and the forge state. Polling (PI12)
//! and the MA-04 bridge (PI14) are added here later. Every route sits behind the session guard in `app::build_app`.

mod pickup;
mod poll;
mod routes;
mod state;
mod task_prompt;

pub use poll::{PollHandle, restart, stop_poll};
pub use state::{ForgeState, SystemResolver, scope_of};

pub(crate) use poll::spawn_startup;
pub(crate) use routes::router;
