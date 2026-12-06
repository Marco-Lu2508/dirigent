//! Browser profile names and on-disk layout (P4 PB4). A profile lives at `<home>/browser/<name>/data`, and no part of
//! that path may be a symbolic link.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::error::BrowserError;

/// Longest accepted profile name.
pub const MAX_PROFILE_LEN: usize = 32;

/// The directories of one browser profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDirs {
    /// `<home>/browser/<name>`, mode 0700.
    pub root: PathBuf,
    /// `<root>/data`, mode 0700: the Chromium `--user-data-dir`.
    pub data: PathBuf,
}

/// Checks that `name` matches `[a-z0-9-]{1,32}`. Rejects `..`, separators, spaces and upper case.
///
/// # Errors
///
/// [`BrowserError::Launch`] when the name is empty, longer than [`MAX_PROFILE_LEN`], or has any other character.
pub fn validate_name(name: &str) -> Result<(), BrowserError> {
    let well_formed = (1..=MAX_PROFILE_LEN).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if well_formed { Ok(()) } else { Err(BrowserError::Launch(format!("invalid profile name {name:?}"))) }
}

/// Creates `<home>/browser/<name>/data` with mode 0700 after checking that no existing part of it is a symlink.
///
/// # Errors
///
/// [`BrowserError::Launch`] for an invalid name, a symlink on the path, or a failed directory creation.
pub fn prepare(home: &Path, name: &str) -> Result<ProfileDirs, BrowserError> {
    validate_name(name)?;
    let browser = home.join("browser");
    let root = browser.join(name);
    let data = root.join("data");
    for part in [&browser, &root, &data] {
        refuse_symlink(part)?;
    }
    fs::create_dir_all(&data).map_err(|e| io_error(&e))?;
    for dir in [&root, &data] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| io_error(&e))?;
    }
    Ok(ProfileDirs { root, data })
}

/// Refuses a path that is a symbolic link. A missing path is fine: it is created next.
fn refuse_symlink(path: &Path) -> Result<(), BrowserError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(BrowserError::Launch(format!("{} is a symbolic link", path.display())))
        }
        _ => Ok(()),
    }
}

fn io_error(e: &std::io::Error) -> BrowserError {
    BrowserError::Launch(format!("profile directory: {e}"))
}
