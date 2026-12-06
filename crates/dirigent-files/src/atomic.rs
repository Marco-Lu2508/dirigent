//! Atomic replacement of a file: temp file in the same directory, write, fsync, permissions, rename.

use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Makes each temp name of this process unique.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Names tried before giving up on finding a free temp name.
const NAME_ATTEMPTS: u32 = 16;

/// Creates a new hidden temp file next to `target` and returns its path and the open handle.
///
/// The name is `.<file name>.tmp.<pid>.<counter>`. It is created with `create_new` (`O_EXCL`), so an existing entry of
/// that name, a symlink included, is never opened, followed or truncated; a clash moves on to the next counter value.
///
/// # Errors
///
/// Returns the I/O error of the create, or `AlreadyExists` when no free name was found in [`NAME_ATTEMPTS`] tries.
pub(crate) fn create_temp(target: &Path) -> std::io::Result<(PathBuf, File)> {
    let dir = target.parent().ok_or(ErrorKind::InvalidInput)?;
    let name = target.file_name().ok_or(ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
    let pid = std::process::id();
    for _ in 0..NAME_ATTEMPTS {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{name}.tmp.{pid}.{n}"));
        match fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Replaces `target` with `bytes` atomically.
///
/// The bytes go to a fresh temp file, which takes the permissions of `mode_from` (the file being replaced; `None`
/// keeps the default of a new file), is fsynced and then renamed over `target`. When any step fails after the temp
/// file exists, the temp file is removed and `target` is left as it was.
///
/// # Errors
///
/// Returns the I/O error of the first failed step.
pub(crate) fn replace_file(target: &Path, bytes: &[u8], mode_from: Option<&Metadata>) -> std::io::Result<()> {
    let (tmp, file) = create_temp(target)?;
    if let Err(err) = write_and_rename(&tmp, target, file, bytes, mode_from) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    sync_parent(target);
    Ok(())
}

/// Writes, fsyncs and renames the temp file. The handle is closed before the rename.
fn write_and_rename(
    tmp: &Path,
    target: &Path,
    mut file: File,
    bytes: &[u8],
    mode_from: Option<&Metadata>,
) -> std::io::Result<()> {
    file.write_all(bytes)?;
    if let Some(meta) = mode_from {
        file.set_permissions(meta.permissions())?;
    }
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, target)
}

/// Best-effort fsync of the directory that holds `target`, so the rename itself is durable.
///
/// The rename has already happened when this runs, so a failure here is not reported.
fn sync_parent(target: &Path) {
    if let Some(handle) = target.parent().and_then(|dir| File::open(dir).ok()) {
        let _ = handle.sync_all();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

    use std::fs;
    use std::sync::atomic::Ordering;

    use super::{COUNTER, NAME_ATTEMPTS, create_temp, replace_file};

    /// Replacing a directory fails at the rename, after the temp file exists; the temp file must be removed.
    #[test]
    fn failed_rename_removes_the_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("d");
        fs::create_dir(&target).unwrap();
        assert!(replace_file(&target, b"x", None).is_err());
        let names: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec!["d".to_owned()], "{names:?}");
    }

    /// Files already sitting at the next temp names are never opened or truncated: `create_temp` skips them and
    /// takes the one free name. Only `NAME_ATTEMPTS - 1` names are taken, so a free name always remains even when
    /// other tests advance the shared counter in between.
    #[test]
    fn existing_name_is_not_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("t.txt");
        let first = COUNTER.load(Ordering::Relaxed);
        let taken = u64::from(NAME_ATTEMPTS) - 1;
        let pid = std::process::id();
        for n in first..first + taken {
            fs::write(tmp.path().join(format!(".t.txt.tmp.{pid}.{n}")), b"KEEP").unwrap();
        }
        let (path, _file) = create_temp(&target).unwrap();
        assert!(path.starts_with(tmp.path()));
        for n in first..first + taken {
            let kept = tmp.path().join(format!(".t.txt.tmp.{pid}.{n}"));
            assert_eq!(fs::read(&kept).unwrap(), b"KEEP", "{kept:?} was truncated");
        }
    }
}
