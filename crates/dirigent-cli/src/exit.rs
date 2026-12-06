//! Stable exit codes of the `dirigent` client (D9). Scripts depend on these numbers: never renumber them.

use std::process::ExitCode;

/// Exit status of a `dirigent` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Exit {
    /// The turn completed.
    Completed = 0,
    /// The agent reported an error.
    AgentError = 1,
    /// Bad arguments, missing configuration or an unusable token file.
    Usage = 2,
    /// The server could not be reached.
    Unreachable = 3,
    /// A permission request the CLI could not answer (`--auto-deny`).
    PermissionDenied = 4,
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        ExitCode::from(exit as u8)
    }
}
