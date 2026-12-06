//! Error type of the files crate.

use dirigent_types::{FileVersion, PathError};

/// Why a file operation was refused or failed.
///
/// No variant carries an absolute path, a file's bytes or an OS message, so an error can be shown to the client as
/// it is. `Conflict` carries the current [`FileVersion`] only.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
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
    /// A save was refused because the file on disk no longer has the expected version.
    #[error("file changed on disk")]
    Conflict {
        /// The version of the file on disk when the save was refused.
        current: FileVersion,
    },
    /// The file is above the size limit for opening in the editor (D9).
    #[error("file is too large to open: {size} bytes")]
    TooLarge {
        /// Size of the file in bytes.
        size: u64,
    },
    /// The file is not a text file the editor can open (wrong kind, NUL bytes or invalid UTF-8).
    #[error("file is not text")]
    NotText,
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
