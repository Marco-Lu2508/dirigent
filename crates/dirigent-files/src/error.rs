//! Error type of the files crate.

use dirigent_types::PathError;

/// Why a file operation was refused or failed.
///
/// No variant carries an absolute path or an OS message, so an error can be shown to the client as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FilesError {
    /// The path, after symlinks are followed, lies outside the workspace root.
    #[error("path escapes the workspace root")]
    PathEscapesRoot,
    /// The path does not exist (or its parent does not exist for a new file).
    #[error("path not found")]
    NotFound,
    /// The path exists but is not a directory.
    #[error("path is not a directory")]
    NotADirectory,
    /// The path exists but is not a regular file.
    #[error("path is not a file")]
    NotAFile,
    /// An I/O operation failed; only the kind is kept.
    #[error("I/O error: {0:?}")]
    Io(std::io::ErrorKind),
    /// The client path failed validation.
    #[error("invalid path: {0}")]
    InvalidPath(#[from] PathError),
}

impl FilesError {
    /// Maps an I/O error to [`FilesError::NotFound`] or [`FilesError::Io`] with its kind only.
    pub(crate) fn from_io(err: &std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound,
            kind => Self::Io(kind),
        }
    }
}
