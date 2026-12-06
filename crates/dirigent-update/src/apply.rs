//! Staging and the atomic replacement of the running binary (plan P5 decision D11).
//!
//! The staged file lives in a directory next to the binary, so the rename never crosses a filesystem. The previous
//! binary is copied to `<binary>.previous` before the rename, so a failure at any step leaves a runnable binary.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::UpdateError;

/// Directory, next to the binary, where verified artifacts are written before the rename.
pub const STAGING_DIR: &str = ".dirigent-update-staging";

/// Path of the kept previous binary for `current`.
#[must_use]
pub fn previous_path(current: &Path) -> PathBuf {
    let mut name = current.as_os_str().to_owned();
    name.push(".previous");
    PathBuf::from(name)
}

/// Writes verified bytes into the staging directory next to `current` and returns the staged path. Only call this
/// after `verify_artifact` has passed.
pub fn stage(current: &Path, bytes: &[u8]) -> Result<PathBuf, UpdateError> {
    let parent = current.parent().ok_or_else(|| UpdateError::Io("binary has no parent directory".into()))?;
    let dir = parent.join(STAGING_DIR);
    fs::create_dir_all(&dir)?;
    let staged = dir.join("dirigent.new");
    let mut file = fs::File::create(&staged)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    set_executable(&staged)?;
    Ok(staged)
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), UpdateError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), UpdateError> {
    Ok(())
}

/// Keeps the current binary as the previous one, then replaces `current` with `staged` by one atomic rename.
/// If the rename fails, `current` is untouched.
pub fn install(current: &Path, staged: &Path) -> Result<(), UpdateError> {
    fs::copy(current, previous_path(current))?;
    fs::rename(staged, current)?;
    Ok(())
}
