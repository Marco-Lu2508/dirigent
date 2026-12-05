//! Errors of the git layer and their classification.

use thiserror::Error;

/// Every way a git operation can fail. The server maps each variant to one API error code.
#[derive(Debug, Error)]
pub enum GitError {
    /// The `git` program could not be started.
    #[error("git is not installed")]
    NotInstalled,
    /// The installed git is older than the feature needs.
    #[error("git {found} is too old, {needed} or newer is needed")]
    TooOld {
        /// Version string reported by the installed git.
        found: String,
        /// Minimum version the feature needs.
        needed: &'static str,
    },
    /// The directory is not a git repository.
    #[error("not a git repository")]
    NotARepo,
    /// Git refused the repository because its owner differs from the current user.
    #[error("repository owner is not trusted")]
    Dubious,
    /// The caller passed a value that failed validation.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The operation stopped on conflicts that must be resolved first.
    #[error("conflict: {0}")]
    Conflict(String),
    /// The feature is not available for this git version or repository state.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A git command exited with an error.
    #[error("git {command} failed (exit {code:?}): {stderr}")]
    Failed {
        /// The git subcommand line, without secrets.
        command: String,
        /// Exit code, `None` when killed by a signal.
        code: Option<i32>,
        /// Standard error of the command.
        stderr: String,
    },
    /// A git command ran longer than its timeout.
    #[error("git {command} timed out")]
    Timeout {
        /// The git subcommand line, without secrets.
        command: String,
    },
    /// The output or the input exceeded a size limit.
    #[error("output too large")]
    TooLarge,
    /// A file system or process I/O error.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

impl GitError {
    /// True only for [`GitError::Conflict`]; the caller keeps the operation state instead of failing it.
    #[must_use]
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict(_))
    }

    /// Classifies a failed git command from its subcommand line, exit code and standard error.
    ///
    /// `dubious ownership` maps to [`GitError::Dubious`], `not a git repository` to
    /// [`GitError::NotARepo`], a held `index.lock` to [`GitError::Conflict`]; everything else is
    /// [`GitError::Failed`]. The stored stderr has its URL credentials removed.
    #[must_use]
    pub fn from_stderr(command: &str, code: Option<i32>, stderr: &str) -> GitError {
        if stderr.contains("dubious ownership") {
            return GitError::Dubious;
        }
        if stderr.contains("not a git repository") {
            return GitError::NotARepo;
        }
        if stderr.contains("index.lock") && stderr.contains("File exists") {
            return GitError::Conflict("another git process is running".into());
        }
        GitError::Failed { command: command.to_string(), code, stderr: crate::paths::redact_url(stderr) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_conflict_is_a_conflict() {
        assert!(GitError::Conflict("x".into()).is_conflict());
        assert!(!GitError::NotARepo.is_conflict());
        assert!(!GitError::InvalidInput("x".into()).is_conflict());
        assert!(!GitError::Unsupported("x".into()).is_conflict());
        assert!(!GitError::TooLarge.is_conflict());
    }
}
