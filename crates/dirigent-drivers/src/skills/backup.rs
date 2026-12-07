//! Backup of an installed pack as a plain tar archive, and the safe restore of such an archive.
//!
//! The archive holds the pack's recorded files under their index paths, so restoring it into an empty root
//! reproduces the installed bytes. Entries are checked before anything is written: no absolute path, no `..`,
//! no link entries, and every name must be one the index would record.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Index, PackError};

/// Largest archive a restore accepts, in bytes.
pub const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// Writes the installed pack `key` (`agent:name`) to `DIRIGENT_HOME/backups/skills/<name>-<version>-<unix>.tar`.
///
/// The archive contains each recorded file at its index path, read from `home`, after a hash check: a file that
/// no longer matches its recorded digest makes the backup fail rather than archive changed bytes.
///
/// # Errors
///
/// [`PackError::NotInstalled`] for an unknown key, [`PackError::HashMismatch`] for a changed file, and
/// [`PackError::Io`] for filesystem failures.
pub fn backup(home: &Path, key: &str) -> Result<PathBuf, PackError> {
    let index = Index::load(home)?;
    let entry = index.packs.get(key).ok_or_else(|| PackError::NotInstalled { key: key.to_owned() })?;
    let name = key.rsplit(':').next().unwrap_or(key);
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());

    let dir = home.join("backups").join("skills");
    fs::create_dir_all(&dir)?;
    let out = dir.join(format!("{name}-{}-{unix}.tar", entry.version));
    let tmp = dir.join(format!(".{name}-{unix}.tmp"));

    let written = (|| -> Result<(), PackError> {
        let file = fs::File::create(&tmp)?;
        let mut builder = tar::Builder::new(file);
        for f in &entry.files {
            let bytes = fs::read(home.join(&f.path))?;
            if super::manifest::sha256_hex(&bytes) != f.sha256 {
                return Err(PackError::HashMismatch { path: f.path.clone() });
            }
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(unix);
            header.set_cksum();
            builder.append_data(&mut header, &f.path, bytes.as_slice())?;
        }
        builder.into_inner()?.sync_all()?;
        fs::rename(&tmp, &out)?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(out)
}

/// Restores a backup archive into `root`, which must be empty or absent. Returns the restored relative paths.
///
/// Every entry is validated before it is written: a regular file, a plain relative path, no `..`, and no entry
/// that would overwrite an existing file. Archives larger than [`MAX_ARCHIVE_BYTES`] are refused.
///
/// # Errors
///
/// [`PackError::BadArchive`] for an unsafe or malformed entry (nothing is written), [`PackError::TooLargeFile`]
/// for an oversized archive, and [`PackError::Io`] for filesystem failures.
pub fn restore_archive(archive: &Path, root: &Path) -> Result<Vec<String>, PackError> {
    if fs::metadata(archive)?.len() > MAX_ARCHIVE_BYTES {
        return Err(PackError::TooLargeFile { path: archive.display().to_string() });
    }

    // First pass: validate every entry and buffer its bytes, so a bad entry writes nothing.
    let mut staged: Vec<(String, Vec<u8>)> = Vec::new();
    let mut tar = tar::Archive::new(fs::File::open(archive)?.take(MAX_ARCHIVE_BYTES));
    for entry in tar.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            return Err(PackError::BadArchive("only regular files are accepted".into()));
        }
        let name = entry.path()?.to_string_lossy().into_owned();
        check_entry_name(&name)?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        staged.push((name, bytes));
    }
    if !staged.iter().any(|(n, _)| n.ends_with("SKILL.md")) {
        return Err(PackError::BadArchive("no SKILL.md entry".into()));
    }

    for (name, _) in &staged {
        if root.join(name).exists() {
            return Err(PackError::Conflict { path: name.clone() });
        }
    }
    let mut restored = Vec::with_capacity(staged.len());
    for (name, bytes) in staged {
        let dest = root.join(&name);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, &bytes)?;
        restored.push(name);
    }
    Ok(restored)
}

/// Accepts only plain relative names of normal components, with no `..`, root or drive prefix.
fn check_entry_name(name: &str) -> Result<(), PackError> {
    if name.is_empty() || name.contains('\\') {
        return Err(PackError::BadArchive(format!("malformed entry `{name}`")));
    }
    for component in Path::new(name).components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(PackError::BadArchive(format!("entry `{name}` escapes the restore root")));
        }
    }
    Ok(())
}
