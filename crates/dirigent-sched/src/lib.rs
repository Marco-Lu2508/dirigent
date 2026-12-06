//! Scheduling for Dirigent: cron parsing, time zones, automations, their store of claims and runs, the runner that
//! fires them, and run history. Depends on `dirigent-drivers`, `dirigent-store` and `dirigent-types`; never on the
//! protocol or the UI.

pub mod automation;
pub mod cron;
pub mod history;
pub mod runner;
pub mod store;
pub mod zone;

/// Errors of the scheduler.
#[derive(Debug, thiserror::Error)]
pub enum SchedError {
    /// The cron expression is malformed, has a seconds field, or is not supported.
    #[error("invalid cron expression: {0}")]
    InvalidCron(String),
    /// The time zone is not an IANA name.
    #[error("invalid time zone: {0}")]
    InvalidZone(String),
    /// No automation or run has the given id.
    #[error("not found: {0}")]
    NotFound(String),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] dirigent_store::StoreError),
    /// The agent driver failed.
    #[error(transparent)]
    Driver(#[from] dirigent_drivers::DriverError),
}
