//! The directory walks behind the path index.
//!
//! The first walk applies `.gitignore`, `.ignore` and hidden-name filtering and yields what is indexed. The second
//! walk applies no filter; the entries it finds that the first walk did not yield are the skipped paths, recorded
//! as maximal entries (a skipped directory covers everything below it). Neither walk follows symbolic links.

use std::collections::HashSet;
use std::path::Path;

use dirigent_types::WorkspacePath;
use ignore::WalkBuilder;

/// Extensions of binary formats, matched case-insensitively. Such files are indexed with the binary flag and are
/// skipped by content search.
const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "avif", "pdf", "zip", "gz", "tar", "7z", "exe", "dll", "so",
    "dylib", "wasm", "mp3", "mp4", "mov", "woff", "woff2", "ttf", "otf",
];

/// One indexed file as the walk reports it.
pub(crate) struct Found {
    /// Path relative to the root, `/`-separated.
    pub(crate) path: String,
    /// Size on disk in bytes.
    pub(crate) size: u64,
    /// True when the extension is in [`BINARY_EXTENSIONS`].
    pub(crate) binary: bool,
}

/// The result of one build walk.
pub(crate) struct Walked {
    /// Indexed files, in walk order (the index sorts them).
    pub(crate) files: Vec<Found>,
    /// Maximal skipped paths: ignored by `.gitignore`/`.ignore` or hidden.
    pub(crate) skipped: HashSet<Box<str>>,
    /// Entries that failed to walk or to stat; only their count is kept.
    pub(crate) errors: usize,
}

/// Walks `root` and returns the indexed files and the skipped paths.
pub(crate) fn walk(root: &Path) -> Walked {
    let mut kept: HashSet<String> = HashSet::new();
    let mut files = Vec::new();
    let mut errors = 0;
    for item in builder(root, true).build() {
        let Ok(ent) = item else {
            errors += 1;
            continue;
        };
        if ent.depth() == 0 {
            continue;
        }
        let Some(rel) = relative(root, ent.path()) else {
            continue;
        };
        // A symlink reports its own file type here, so links are never indexed as files.
        if ent.file_type().is_some_and(|t| t.is_file()) {
            match ent.metadata() {
                Ok(meta) => {
                    files.push(Found { binary: is_binary(&rel), size: meta.len(), path: rel.clone() });
                }
                Err(_) => errors += 1,
            }
        }
        kept.insert(rel);
    }
    let skipped = skipped_paths(root, &kept);
    Walked { files, skipped, errors }
}

/// The unfiltered walk: every entry that the filtered walk did not keep, maximal.
fn skipped_paths(root: &Path, kept: &HashSet<String>) -> HashSet<Box<str>> {
    let mut skipped: HashSet<Box<str>> = HashSet::new();
    for item in builder(root, false).build() {
        let Ok(ent) = item else {
            continue;
        };
        if ent.depth() == 0 {
            continue;
        }
        let Some(rel) = relative(root, ent.path()) else {
            continue;
        };
        // The walk yields a directory before its children, so an ancestor is always decided first.
        if kept.contains(&rel) || covered(&rel, &skipped) {
            continue;
        }
        skipped.insert(rel.into_boxed_str());
    }
    skipped
}

/// Builds a walk of `root` that never follows links and never enters `.git`. `filtered` turns on the ignore rules
/// and hidden-name filtering; without it the walk sees every entry, but still does not descend into `.git`, so the
/// unfiltered walk records `.git` itself as one skipped entry.
fn builder(root: &Path, filtered: bool) -> WalkBuilder {
    let mut b = WalkBuilder::new(root);
    let owned = root.to_path_buf();
    b.standard_filters(filtered)
        .hidden(filtered)
        .follow_links(false)
        .require_git(false)
        .filter_entry(move |e| !inside_git(&owned, e.path()));
    b
}

/// `true` when a `.git` component lies strictly above `path`, so `.git` itself is kept and its children are not.
fn inside_git(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let mut parts: Vec<_> = rel.components().collect();
    parts.pop();
    parts.iter().any(|c| c.as_os_str() == ".git")
}

/// The path of `child` relative to `root`, `/`-separated, or `None` when it cannot be a [`WorkspacePath`].
fn relative(root: &Path, child: &Path) -> Option<String> {
    let rel = child.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in rel.components() {
        parts.push(component.as_os_str().to_str()?);
    }
    let joined = parts.join("/");
    WorkspacePath::new(&joined).ok().map(|_| joined)
}

/// `true` when `path` itself or one of its ancestor directories is in `skipped`.
pub(crate) fn covered(path: &str, skipped: &HashSet<Box<str>>) -> bool {
    skipped.contains(path) || path.match_indices('/').any(|(i, _)| skipped.contains(&path[..i]))
}

/// `true` when the extension of `path` is a binary format, compared case-insensitively.
fn is_binary(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| BINARY_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(ext)))
}
