//! Errors of the Hermes integration. Messages never contain tickets or other secrets.

/// Errors from running Hermes commands, tickets and the SSH tunnel.
#[derive(Debug, thiserror::Error)]
pub enum HermesError {
    /// The Hermes executable could not be found.
    #[error("Hermes is not installed or not on PATH")]
    NotInstalled,
    /// `hermes gateway attach` reported a state that does not allow attaching.
    #[error("Hermes reported `{state}` (exit {exit_code}): {message}")]
    Verdict {
        /// Exit code of the command.
        exit_code: i32,
        /// State named in the verdict, or `unknown` when none was printed.
        state: String,
        /// Machine-readable reason from Hermes, when it gave one.
        reason_code: Option<String>,
        /// Human-readable message from Hermes; may be empty.
        message: String,
    },
    /// A gateway ticket could not be minted.
    #[error("gateway ticket request failed: {0}")]
    Ticket(String),
    /// An SSH command failed.
    #[error("ssh failed: {0}")]
    Ssh(String),
    /// Reading or writing a local file or process failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Hermes printed output that does not match the documented contract.
    #[error("unexpected Hermes output: {0}")]
    Protocol(String),
}
