//! Errors of the search crate. No variant carries a path or an OS message.

/// Why an index operation failed.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    /// The file watcher could not be started on the workspace root.
    #[error("file watcher failed: {0}")]
    Watch(#[from] notify::Error),
    /// The rebuild thread could not be started.
    #[error("I/O error: {0:?}")]
    Io(std::io::ErrorKind),
    /// The blocking build task panicked or was cancelled.
    #[error("index build task failed")]
    Join,
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.kind())
    }
}
