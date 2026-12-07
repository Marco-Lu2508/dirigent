//! Orchestration and scheduling for Dirigent.
//!
//! Orchestration: delegations (a parent agent starts a child session), tasks (kanban cards that run in their own
//! worktree and merge only after approval), the ask-user policy and the global halt. Session creation and stop are
//! injected through a trait that the server implements.
//!
//! Scheduling: cron parsing, time zones, automations, their store of claims and runs, the runner that fires them and
//! run history.
//!
//! The crate depends on `dirigent-drivers`, `dirigent-store` and `dirigent-types`; never on the protocol or the UI.

pub mod audit_ask;
pub mod automation;
pub mod budget;
pub mod cron;
pub mod crud;
pub mod delegation;
pub mod error;
pub mod halt;
pub mod heartbeat;
pub mod history;
pub mod notify;
pub mod personal;
pub mod runner;
pub mod scheduler;
pub mod source;
pub mod spawn;
pub mod store;
pub mod tasks;
pub mod zone;

pub use store::{AutomationStore, Fire};

/// Errors of the scheduler.
#[derive(Debug, thiserror::Error)]
pub enum SchedError {
    /// The cron expression is malformed, has a seconds field, or is not supported.
    #[error("invalid cron expression: {0}")]
    InvalidCron(String),
    /// The time zone is not an IANA name.
    #[error("invalid time zone: {0}")]
    InvalidZone(String),
    /// An automation draft breaks a rule (name, prompt or working directory).
    #[error("invalid automation: {0}")]
    InvalidAutomation(String),
    /// A name is already used by another automation.
    #[error("conflict: {0}")]
    Conflict(String),
    /// No automation or run has the given id.
    #[error("not found: {0}")]
    NotFound(String),
    /// A personal agent field (persona, rules, body or agent id) breaks a rule.
    #[error("invalid personal agent: {0}")]
    InvalidPersonal(String),
    /// A path would leave the data root or passes through a symlink.
    #[error("unsafe path: {0}")]
    UnsafePath(String),
    /// A filesystem operation failed.
    #[error("io error: {0}")]
    Io(String),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] dirigent_store::StoreError),
    /// A push endpoint failed the address or scheme checks (SSRF guard).
    #[error("unsafe push endpoint: {0}")]
    UnsafeEndpoint(String),
    /// The agent driver failed.
    #[error(transparent)]
    Driver(#[from] dirigent_drivers::DriverError),
}
