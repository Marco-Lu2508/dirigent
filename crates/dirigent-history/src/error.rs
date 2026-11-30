//! Errors of history sources and the registry.

use std::path::PathBuf;

use dirigent_types::AgentId;

/// What can go wrong while reading another agent's history. Parse problems inside a session are not errors:
/// sources skip what they cannot read and report it through [`crate::LoadedSession::skipped_lines`].
#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    /// A file or directory could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The path that failed.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The session's file or record no longer exists.
    #[error("session not found: {0}")]
    NotFound(String),
    /// No source is registered for this agent.
    #[error("no history source for agent {0}")]
    UnknownSource(AgentId),
    /// A source for this agent is already registered.
    #[error("a history source for agent {0} is already registered")]
    DuplicateSource(AgentId),
    /// The data is not in a format this source understands at all (not merely an unknown record).
    #[error("unsupported data in {path}: {message}")]
    Unsupported {
        /// The file that holds the data.
        path: PathBuf,
        /// What was wrong, for logs.
        message: String,
    },
}

impl HistoryError {
    /// Wraps an I/O error with the path it happened on.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        if source.kind() == std::io::ErrorKind::NotFound {
            return Self::NotFound(path.into().display().to_string());
        }
        Self::Io { path: path.into(), source }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_becomes_not_found() {
        let err = HistoryError::io("/nope", std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(matches!(err, HistoryError::NotFound(path) if path == "/nope"));
        let err = HistoryError::io("/x", std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(matches!(err, HistoryError::Io { .. }));
    }
}
