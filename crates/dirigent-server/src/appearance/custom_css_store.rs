//! Custom CSS storage (P5 look, `PFL8b`, D10). The stylesheet is sanitised before it gets here; this module only writes
//! and finds files. Files live under `<data dir>/custom-css/<uuid>.css`, and the id is a server-generated UUID, so a
//! client never names a path.

use std::path::{Path, PathBuf};

use uuid::Uuid;

/// Directory under the data dir that holds the stored stylesheets.
const DIR: &str = "custom-css";

/// Writes the sanitised stylesheet `css` under `id` and returns the path written.
///
/// # Errors
///
/// Returns the I/O error when the directory cannot be created or the file cannot be written.
pub fn save(root: &Path, id: &str, css: &str) -> std::io::Result<PathBuf> {
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.css"));
    std::fs::write(&path, css.as_bytes())?;
    Ok(path)
}

/// The path of the stylesheet stored under `id`, or `None` when `id` is not a UUID or nothing has it.
#[must_use]
pub fn find(root: &Path, id: &str) -> Option<PathBuf> {
    let canonical = Uuid::parse_str(id).ok()?.as_hyphenated().to_string();
    let path = root.join(DIR).join(format!("{canonical}.css"));
    path.is_file().then_some(path)
}
