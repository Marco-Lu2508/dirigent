//! Removing an installed pack: exactly the files its index entry lists, then the entry itself.
//!
//! Directories are never deleted by glob. A directory the install created is removed only when it is empty, so a
//! user file added next to the pack survives removal.

use std::fs;
use std::path::{Path, PathBuf};

use super::{Index, PackError, index_path};

/// Removes the installed pack `key` (`agent:name`) from `home` and from its skill root.
///
/// `home` is `DIRIGENT_HOME`. Index paths are resolved against `home`, so the recorded locations are the only
/// locations touched. A file that is already gone is not an error.
///
/// # Errors
///
/// Returns [`PackError::NotInstalled`] when the index has no such key, and [`PackError::Io`] when a listed file
/// cannot be removed.
pub fn remove(home: &Path, key: &str) -> Result<(), PackError> {
    let mut index = Index::load(home)?;
    let entry =
        index.packs.get(key).cloned().ok_or_else(|| PackError::NotInstalled { key: key.to_owned() })?;

    for file in &entry.files {
        let path = home.join(&file.path);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(PackError::Io(e)),
        }
    }

    // Only the directories the install created are candidates, deepest first, and only when empty.
    let mut dirs: Vec<PathBuf> = entry.created_dirs.iter().map(|d| home.join(d)).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for dir in dirs {
        // A non-empty directory (a user file) is left alone; `remove_dir` refuses it.
        let _ = fs::remove_dir(&dir);
    }

    index.packs.remove(key);
    if index.packs.is_empty() {
        // No pack left: the index file and its directory go too, so the tree is as it was before the first install.
        match fs::remove_file(index_path(home)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(PackError::Io(e)),
        }
        let _ = fs::remove_dir(home.join("skills"));
        return Ok(());
    }
    index.save(home)
}
