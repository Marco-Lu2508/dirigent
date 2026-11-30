//! Checks of project folders and names: an absolute path to an existing directory, stored canonical, inside one of the
//! configured project roots when any are set.

use std::path::{Path, PathBuf};

use dirigent_protocol::api::ErrorCode;

use crate::error::HttpError;

/// Longest project name, in characters.
pub const MAX_NAME_CHARS: usize = 80;

/// A folder that may become a project.
pub struct Folder {
    /// Canonical absolute path, as stored.
    pub path: String,
    /// The folder name, used when the request gives no name.
    pub default_name: String,
}

fn bad(message: &str) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// Resolves `raw` to a canonical folder. Empty `roots` allow any folder.
///
/// # Errors
///
/// Returns `BadRequest` if the path is relative, does not exist, is not a directory, is not valid UTF-8 or lies
/// outside every root.
pub fn resolve_folder(raw: &str, roots: &[String]) -> Result<Folder, HttpError> {
    let given = Path::new(raw);
    if !given.is_absolute() {
        return Err(bad("project path must be absolute"));
    }
    let canonical = std::fs::canonicalize(given).map_err(|_| bad("project path does not exist"))?;
    if !canonical.is_dir() {
        return Err(bad("project path is not a directory"));
    }
    if !roots.is_empty() && !roots.iter().any(|root| within_root(&canonical, root)) {
        return Err(bad("project path is outside the configured project roots"));
    }
    let default_name = canonical
        .file_name()
        .map_or_else(|| "project".to_owned(), |name| name.to_string_lossy().into_owned());
    let path = canonical.to_str().ok_or_else(|| bad("project path is not valid UTF-8"))?.to_owned();
    Ok(Folder { path, default_name })
}

/// Whether `path` is `root` or lies below it. A root that cannot be canonicalised is compared as given.
fn within_root(path: &Path, root: &str) -> bool {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    path.starts_with(root)
}

/// Checks a project name: 1 to [`MAX_NAME_CHARS`] characters.
///
/// # Errors
///
/// Returns `BadRequest` for an empty or too long name.
pub fn check_name(name: &str) -> Result<(), HttpError> {
    let chars = name.chars().count();
    if (1..=MAX_NAME_CHARS).contains(&chars) {
        Ok(())
    } else {
        Err(bad("project name must be 1 to 80 characters"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_and_missing_paths_are_refused() {
        assert!(resolve_folder("relative/dir", &[]).is_err());
        assert!(resolve_folder("/definitely/not/here/cv15", &[]).is_err());
    }

    #[test]
    fn name_bounds_are_enforced() {
        assert!(check_name("").is_err());
        assert!(check_name(&"n".repeat(80)).is_ok());
        assert!(check_name(&"n".repeat(81)).is_err());
    }
}
