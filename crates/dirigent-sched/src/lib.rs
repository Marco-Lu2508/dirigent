//! Orchestration service of Dirigent: delegations (a parent agent starts a child session), tasks (kanban cards that
//! run in their own worktree and merge only after approval), the ask-user policy and the global halt. The crate
//! depends on drivers and store only (see `docs/ARCHITECTURE.md`); session creation and stop are injected through a
//! trait that the server implements.

pub mod budget;
pub mod delegation;
pub mod error;
pub mod halt;
pub mod source;
pub mod tasks;
