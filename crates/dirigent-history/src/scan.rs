//! Helpers for sources that keep one file per session: a bounded directory walk and file stamps.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::HistoryError;
use crate::meta::{SourceLocation, SourceStamp};
use crate::source::ScanEntry;

/// Milliseconds since the Unix epoch; times before the epoch become negative, unreadable ones 0.
#[must_use]
pub fn system_time_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    }
}

/// The stamp of a file: its size and modification time.
pub fn file_stamp(path: &Path) -> Result<SourceStamp, HistoryError> {
    let metadata = std::fs::metadata(path).map_err(|err| HistoryError::io(path, err))?;
    let modified_ms = metadata.modified().map_or(0, system_time_ms);
    Ok(SourceStamp { len: metadata.len(), modified_ms })
}

/// Walks `root` down to `max_depth` directory levels (files directly in `root` are depth 0) and returns every
/// regular file for which `accept` is true, with its stamp, sorted by path.
///
/// Directory symlinks are not followed (no cycles), paths that are not valid UTF-8 are skipped (they could not
/// be stored or shown), unreadable subdirectories are skipped, and a missing `root` yields an empty list.
pub fn scan_files(
    root: &Path,
    max_depth: usize,
    accept: &dyn Fn(&Path) -> bool,
) -> Result<Vec<ScanEntry>, HistoryError> {
    let mut found = Vec::new();
    match std::fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(found),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(err) => return Err(HistoryError::io(root, err)),
    }
    let mut pending: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.to_str().is_none() {
                continue;
            }
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_dir() {
                if depth < max_depth {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            if !accept(&path) {
                continue;
            }
            // `metadata` follows a file symlink; a dangling one, or one to a directory, is skipped.
            let Ok(metadata) = std::fs::metadata(&path) else { continue };
            if metadata.is_file() {
                let modified_ms = metadata.modified().map_or(0, system_time_ms);
                let stamp = SourceStamp { len: metadata.len(), modified_ms };
                found.push(ScanEntry { location: SourceLocation::file(path), stamp });
            }
        }
    }
    found.sort_by(|a, b| a.location.cmp(&b.location));
    Ok(found)
}

/// Whether `path` has the given extension (without the dot), compared exactly.
#[must_use]
pub fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some(extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_to_the_requested_depth_and_filters() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        for file in ["top.jsonl", "a/one.jsonl", "a/b/two.jsonl", "a/b/c/three.jsonl", "a/skip.txt"] {
            std::fs::write(root.join(file), b"{}\n").unwrap();
        }
        let accept = |path: &Path| has_extension(path, "jsonl");
        let names = |entries: Vec<ScanEntry>| -> Vec<String> {
            entries
                .iter()
                .map(|e| e.location.path.strip_prefix(root).unwrap().display().to_string())
                .collect()
        };
        assert_eq!(names(scan_files(root, 1, &accept).unwrap()), ["a/one.jsonl", "top.jsonl"]);
        assert_eq!(scan_files(root, 3, &accept).unwrap().len(), 4);
        let entries = scan_files(root, 0, &accept).unwrap();
        assert_eq!(entries[0].stamp.len, 3);
        assert!(entries[0].stamp.modified_ms > 0);
    }

    #[test]
    fn a_missing_root_is_empty_not_an_error() {
        let found = scan_files(Path::new("/definitely/not/here"), 2, &|_| true).unwrap();
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn times_before_the_epoch_are_negative() {
        let before = UNIX_EPOCH - std::time::Duration::from_millis(5);
        assert_eq!(system_time_ms(before), -5);
        assert_eq!(system_time_ms(UNIX_EPOCH + std::time::Duration::from_millis(7)), 7);
    }
}
