//! The write side of unpacking: every entry goes through here, so the rules live in one place.
//!
//! Each write is checked against the destination root. Parent directories are created one component at a time and
//! refused if an existing component is a symlink, so an archive cannot plant a link and then write through it.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::{UnpackLimits, UnpackReport, copy_bounded};
use crate::error::ArchiveError;

pub(super) struct Sink {
    root: PathBuf,
    limits: UnpackLimits,
    entries: u64,
    remaining: u64,
    bytes: u64,
    files: Vec<PathBuf>,
}

impl Sink {
    pub(super) fn new(dest: &Path, limits: UnpackLimits) -> Result<Self, ArchiveError> {
        fs::create_dir_all(dest)?;
        let root = dest.canonicalize()?;
        Ok(Self { root, limits, entries: 0, remaining: limits.max_total_bytes, bytes: 0, files: Vec::new() })
    }

    /// Counts one entry and refuses once the entry cap is passed.
    pub(super) fn count(&mut self) -> Result<(), ArchiveError> {
        self.entries += 1;
        if self.entries > self.limits.max_entries {
            return Err(ArchiveError::LimitExceeded { what: "entry count", limit: self.limits.max_entries });
        }
        Ok(())
    }

    /// Creates the directory `rel` and its missing parents. Refuses symlinks on the way.
    pub(super) fn mkdir(&mut self, rel: &Path) -> Result<(), ArchiveError> {
        self.count()?;
        let target = self.checked_parent_chain(rel)?;
        // create_dir_all follows a symlink in the last component, so refuse one explicitly.
        if fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(ArchiveError::UnsafeEntry {
                name: rel.display().to_string(),
                reason: "directory over symlink",
            });
        }
        fs::create_dir_all(&target)?;
        Ok(())
    }

    /// Writes a regular file `rel` from `source`. The file mode is 0644 (or `mode` when given) with setuid and setgid
    /// stripped. Existing files are replaced, never followed.
    pub(super) fn write_file(
        &mut self,
        rel: &Path,
        mut source: impl Read,
        mode: Option<u32>,
    ) -> Result<(), ArchiveError> {
        self.count()?;
        let target = self.checked_parent_chain(rel)?;
        if let Ok(meta) = fs::symlink_metadata(&target) {
            if meta.is_dir() {
                return Err(ArchiveError::UnsafeEntry {
                    name: rel.display().to_string(),
                    reason: "file over directory",
                });
            }
            fs::remove_file(&target)?;
        }
        let mut file = fs::File::create(&target)?;
        let written = copy_bounded(&mut source, &mut file, &mut self.remaining, self.limits.max_total_bytes)?;
        drop(file);
        self.bytes += written;
        set_mode(&target, mode.unwrap_or(0o644))?;
        self.files.push(rel.to_path_buf());
        Ok(())
    }

    /// Creates a symbolic link `rel` pointing at `target_rel`, which was already resolved inside the root.
    /// The link itself is verified to stay inside the root.
    pub(super) fn symlink(&mut self, rel: &Path, target_rel: &Path) -> Result<(), ArchiveError> {
        self.count()?;
        let link = self.checked_parent_chain(rel)?;
        if fs::symlink_metadata(&link).is_ok() {
            fs::remove_file(&link)?;
        }
        make_symlink(target_rel, &link)?;
        Ok(())
    }

    pub(super) fn finish(self) -> UnpackReport {
        UnpackReport { entries: self.entries, bytes: self.bytes, files: self.files }
    }

    /// Resolves `rel` under the root, creating its parents. Refuses any existing component that is a symlink.
    fn checked_parent_chain(&self, rel: &Path) -> Result<PathBuf, ArchiveError> {
        let mut cur = self.root.clone();
        let parts: Vec<_> = rel.components().collect();
        for (i, part) in parts.iter().enumerate() {
            cur.push(part);
            if i + 1 == parts.len() {
                break;
            }
            match fs::symlink_metadata(&cur) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(ArchiveError::UnsafeEntry {
                        name: rel.display().to_string(),
                        reason: "write through a symlink",
                    });
                }
                Ok(meta) if !meta.is_dir() => {
                    return Err(ArchiveError::UnsafeEntry {
                        name: rel.display().to_string(),
                        reason: "parent is not a directory",
                    });
                }
                Ok(_) => {}
                Err(_) => fs::create_dir(&cur)?,
            }
        }
        if !cur.starts_with(&self.root) {
            return Err(ArchiveError::UnsafeEntry {
                name: rel.display().to_string(),
                reason: "outside destination",
            });
        }
        Ok(cur)
    }
}

#[cfg(unix)]
fn make_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn make_symlink(_target: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "symlinks need a Unix host"))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // Setuid, setgid and sticky bits are never kept from an archive.
    let mut mode = mode & 0o777;
    // An archive may carry a file with no owner-read bit (for example 0000). The installer must still read it to
    // hash it and delete it later, so when the owner-read bit is missing the owner also gets read and write.
    if mode & 0o400 == 0 {
        mode |= 0o600;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Sink;
    use crate::archive::UnpackLimits;

    /// Writes one file `f` with `mode` and returns its permission bits (setuid, setgid and sticky included).
    #[cfg(unix)]
    fn written_mode(mode: Option<u32>) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let mut sink = Sink::new(dir.path(), UnpackLimits::default()).expect("sink");
        sink.write_file(Path::new("f"), &b"x"[..], mode).expect("write");
        std::fs::metadata(dir.path().join("f")).expect("file").permissions().mode() & 0o7777
    }

    /// Setuid, setgid and sticky bits from an archive are never kept.
    #[cfg(unix)]
    #[test]
    fn setuid_setgid_and_sticky_are_stripped() {
        assert_eq!(written_mode(Some(0o4755)), 0o755);
        assert_eq!(written_mode(Some(0o2755)), 0o755);
        assert_eq!(written_mode(Some(0o1777)), 0o777);
    }

    /// A file without a mode gets 0644.
    #[cfg(unix)]
    #[test]
    fn missing_mode_is_0644() {
        assert_eq!(written_mode(None), 0o644);
    }
}
