//! The canonical workspace root and the resolution of client paths under it.

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_types::WorkspacePath;

use crate::error::FilesError;
use crate::path::{is_within, to_relative};

/// A canonical project root. Every path it resolves lies inside it.
///
/// The root is canonicalised once at registration. Client paths are joined onto it and checked again after
/// symlinks are followed, so a symlink whose target lies outside the root is refused. Hard links are not
/// checked: a hard link to an outside file is indistinguishable from the file itself (documented limitation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRoot {
    canonical: PathBuf,
}

impl WorkspaceRoot {
    /// Canonicalises `path` and registers it as a workspace root.
    ///
    /// # Errors
    ///
    /// Returns [`FilesError::NotFound`] when `path` does not exist, [`FilesError::NotADirectory`] when it is not a
    /// directory, and [`FilesError::Io`] for other I/O failures.
    pub fn register(path: &Path) -> Result<Self, FilesError> {
        let canonical = fs::canonicalize(path).map_err(|e| FilesError::from_io(&e))?;
        if !canonical.is_dir() {
            return Err(FilesError::NotADirectory);
        }
        Ok(Self { canonical })
    }

    /// The canonical root directory.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.canonical
    }

    /// Resolves a client path to a canonical location under the root.
    ///
    /// The path is joined onto the root and canonicalised. A path that does not exist yet (a file about to be
    /// created) is accepted when its parent exists and resolves inside the root.
    ///
    /// # Errors
    ///
    /// Returns [`FilesError::PathEscapesRoot`] when the resolved location lies outside the root (including a
    /// dangling symlink, whose target cannot be checked), [`FilesError::NotFound`] when the path or its parent
    /// does not exist, and [`FilesError::Io`] for other I/O failures.
    pub fn resolve(&self, p: &WorkspacePath) -> Result<PathBuf, FilesError> {
        let joined = self.canonical.join(to_relative(p));
        match fs::canonicalize(&joined) {
            Ok(full) => self.confine(full),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => self.resolve_new(&joined),
            Err(err) => Err(FilesError::from_io(&err)),
        }
    }

    /// Resolves a path that canonicalisation could not find: a new file in an existing directory.
    fn resolve_new(&self, joined: &Path) -> Result<PathBuf, FilesError> {
        // The entry exists as a symlink but its target does not: refuse, the target cannot be checked.
        if fs::symlink_metadata(joined).is_ok() {
            return Err(FilesError::PathEscapesRoot);
        }
        let (Some(parent), Some(name)) = (joined.parent(), joined.file_name()) else {
            return Err(FilesError::NotFound);
        };
        let parent = fs::canonicalize(parent).map_err(|e| FilesError::from_io(&e))?;
        self.confine(parent.join(name))
    }

    /// Accepts `full` only when it lies inside the canonical root.
    fn confine(&self, full: PathBuf) -> Result<PathBuf, FilesError> {
        if is_within(&full, &self.canonical) { Ok(full) } else { Err(FilesError::PathEscapesRoot) }
    }
}
