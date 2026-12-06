//! Directory listing for the file browser. Entries are classified without following symlinks out of the root.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use dirigent_types::{DirEntry, FileKind, WorkspacePath};

use crate::error::FilesError;
use crate::kind::{SNIFF_LEN, TOO_LARGE_BYTES, kind_of};
use crate::root::WorkspaceRoot;

/// A directory listing and the number of names that were left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// The entries, directories first, then by case-insensitive name.
    pub entries: Vec<DirEntry>,
    /// Names skipped because they are not valid UTF-8 or cannot form a [`WorkspacePath`].
    pub skipped: usize,
}

/// Lists the entries of `dir` under `root`. See [`list_dir_counted`]; this returns only the entries.
///
/// # Errors
///
/// Same as [`list_dir_counted`].
pub fn list_dir(
    root: &WorkspaceRoot,
    dir: &WorkspacePath,
    ignored: &dyn Fn(&WorkspacePath) -> bool,
) -> Result<Vec<DirEntry>, FilesError> {
    list_dir_counted(root, dir, ignored).map(|listing| listing.entries)
}

/// Lists the entries of `dir` under `root`, sorted with directories first and then by name, case-insensitively.
///
/// Symbolic links are never followed out of the root: a link whose target lies outside the root (or is dangling) is
/// listed as a file of kind `Binary` with size `0`, and its target content is never read. `ignored` decides the
/// `ignored` flag of each entry.
///
/// # Errors
///
/// Returns [`FilesError::PathEscapesRoot`] or [`FilesError::NotFound`] when `dir` cannot be resolved under the root,
/// [`FilesError::NotADirectory`] when it is not a directory, and [`FilesError::Io`] for other I/O failures.
pub fn list_dir_counted(
    root: &WorkspaceRoot,
    dir: &WorkspacePath,
    ignored: &dyn Fn(&WorkspacePath) -> bool,
) -> Result<Listing, FilesError> {
    let resolved = root.resolve(dir)?;
    if !fs::metadata(&resolved).map_err(|e| FilesError::from_io(&e))?.is_dir() {
        return Err(FilesError::NotADirectory);
    }
    let read = fs::read_dir(&resolved).map_err(|e| FilesError::from_io(&e))?;
    let mut entries = Vec::new();
    let mut skipped = 0;
    for item in read {
        let item = item.map_err(|e| FilesError::from_io(&e))?;
        let Ok(name) = item.file_name().into_string() else {
            skipped += 1;
            continue;
        };
        let Ok(path) = WorkspacePath::new(&format!("{}/{name}", dir.as_str())) else {
            skipped += 1;
            continue;
        };
        match describe(root, &item.path(), name, path, ignored) {
            Ok(entry) => entries.push(entry),
            // The entry was removed between the directory read and its stat: it is no longer part of the listing.
            Err(FilesError::NotFound) => skipped += 1,
            Err(err) => return Err(err),
        }
    }
    entries.sort_by(|a, b| {
        (!a.is_dir)
            .cmp(&!b.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(Listing { entries, skipped })
}

/// Builds the entry of one child. The child's metadata is read without following a symlink.
fn describe(
    root: &WorkspaceRoot,
    child: &Path,
    name: String,
    path: WorkspacePath,
    ignored: &dyn Fn(&WorkspacePath) -> bool,
) -> Result<DirEntry, FilesError> {
    let meta = fs::symlink_metadata(child).map_err(|e| FilesError::from_io(&e))?;
    let is_ignored = ignored(&path);
    if meta.file_type().is_symlink() {
        return Ok(describe_symlink(root, name, path, is_ignored));
    }
    let ext = extension(&name);
    if meta.is_dir() {
        return Ok(DirEntry { name, path, is_dir: true, size: 0, kind: FileKind::Text, ignored: is_ignored });
    }
    let size = meta.len();
    let kind = if meta.is_file() { sniff(child, size, ext)? } else { FileKind::Binary };
    Ok(DirEntry { name, path, is_dir: false, size, kind, ignored: is_ignored })
}

/// Builds the entry of a symlink. Its target is described only when it resolves inside the root.
fn describe_symlink(root: &WorkspaceRoot, name: String, path: WorkspacePath, is_ignored: bool) -> DirEntry {
    let outside = || DirEntry {
        name: name.clone(),
        path: path.clone(),
        is_dir: false,
        size: 0,
        kind: FileKind::Binary,
        ignored: is_ignored,
    };
    let Ok(target) = root.resolve(&path) else {
        return outside();
    };
    let Ok(meta) = fs::metadata(&target) else {
        return outside();
    };
    if meta.is_dir() {
        return DirEntry { name, path, is_dir: true, size: 0, kind: FileKind::Text, ignored: is_ignored };
    }
    let size = if meta.is_file() { meta.len() } else { 0 };
    let kind = if meta.is_file() {
        sniff(&target, size, extension(&name)).unwrap_or(FileKind::Binary)
    } else {
        FileKind::Binary
    };
    DirEntry { name, path, is_dir: false, size, kind, ignored: is_ignored }
}

/// Reads the first bytes of a regular file and classifies it. A file above the open limit is not read.
fn sniff(file: &Path, size: u64, ext: &str) -> Result<FileKind, FilesError> {
    let head = if size > TOO_LARGE_BYTES { Vec::new() } else { read_head(file)? };
    Ok(kind_of(file, &head, size, ext))
}

/// The first [`SNIFF_LEN`] bytes of `file`.
fn read_head(file: &Path) -> Result<Vec<u8>, FilesError> {
    let handle = File::open(file).map_err(|e| FilesError::from_io(&e))?;
    let mut head = Vec::with_capacity(SNIFF_LEN);
    handle.take(SNIFF_LEN as u64).read_to_end(&mut head).map_err(|e| FilesError::from_io(&e))?;
    Ok(head)
}

/// The extension of `name` without the dot, or `""`.
fn extension(name: &str) -> &str {
    Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("")
}
