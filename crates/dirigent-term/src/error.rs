//! Typed errors of the terminal crate. Every fallible public function returns [`TermError`].

use thiserror::Error;

/// Errors of terminal sessions: spawning, working directory, limits and I/O.
#[derive(Debug, Error)]
pub enum TermError {
    /// The program could not be spawned on a PTY.
    #[error("spawn failed: {0}")]
    Spawn(String),
    /// The requested working directory resolves outside the allowed root.
    #[error("working directory is outside the allowed root")]
    CwdOutsideRoot,
    /// The requested working directory does not exist.
    #[error("working directory does not exist")]
    CwdNotFound,
    /// A configured limit was reached; the payload names the limit.
    #[error("limit reached: {0}")]
    Limit(&'static str),
    /// The session is not running.
    #[error("session is not running")]
    NotRunning,
    /// The terminal does not exist or belongs to another session. Both cases look the same to the caller.
    #[error("terminal not found")]
    NotFound,
    /// An I/O error on the PTY or the file system.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl TermError {
    /// Returns true only for [`TermError::Limit`], so callers can map limits to a distinct response.
    #[must_use]
    pub fn is_limit(&self) -> bool {
        matches!(self, Self::Limit(_))
    }
}

#[cfg(test)]
mod tests {
    use super::TermError;

    #[test]
    fn is_limit_is_true_only_for_limit() {
        assert!(TermError::Limit("sessions").is_limit());
        assert!(!TermError::Spawn("x".into()).is_limit());
        assert!(!TermError::CwdOutsideRoot.is_limit());
        assert!(!TermError::CwdNotFound.is_limit());
        assert!(!TermError::NotRunning.is_limit());
        assert!(!TermError::Io(std::io::Error::other("x")).is_limit());
    }
}
