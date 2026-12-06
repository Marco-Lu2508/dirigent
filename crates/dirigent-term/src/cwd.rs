//! Working-directory guard: resolves a requested directory inside the session root.
//!
//! The root and the request are canonicalised, so symlinks that resolve outside the root are
//! rejected by the containment check. A missing path is reported as [`TermError::CwdNotFound`],
//! unless its lexical form already escapes the root, which is reported as
//! [`TermError::CwdOutsideRoot`] first.

use std::path::{Component, Path, PathBuf};

use crate::error::TermError;

/// Resolves `requested` (relative to `root`, or absolute) to a canonical directory inside `root`.
///
/// # Errors
///
/// - [`TermError::CwdOutsideRoot`] when the canonical path, or the lexical path of a missing
///   path, is not inside the canonical root.
/// - [`TermError::CwdNotFound`] when the path does not exist (and stays inside the root).
pub fn resolve_cwd(root: &Path, requested: &Path) -> Result<PathBuf, TermError> {
    let root = root.canonicalize().map_err(|_| TermError::CwdNotFound)?;
    let joined = if requested.is_absolute() { requested.to_path_buf() } else { root.join(requested) };
    match joined.canonicalize() {
        Ok(canonical) if canonical.starts_with(&root) => Ok(canonical),
        Ok(_) => Err(TermError::CwdOutsideRoot),
        Err(_) => {
            if lexical_normal(&joined).starts_with(&root) {
                Err(TermError::CwdNotFound)
            } else {
                Err(TermError::CwdOutsideRoot)
            }
        }
    }
}

/// Removes `.` and resolves `..` without touching the file system.
fn lexical_normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
