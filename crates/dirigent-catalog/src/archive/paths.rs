//! Path rules for archive entries: relative, normal components only, no backslashes, no `..`.

use std::path::{Component, Path, PathBuf};

use crate::error::ArchiveError;

/// Accepts only relative paths made of normal components. Rejects absolute paths, `..`, drive prefixes, empty names
/// and backslashes (a Windows separator that some tools still write into zip names).
pub fn safe_rel(name: &str) -> Result<PathBuf, ArchiveError> {
    let unsafe_entry = |reason: &'static str| ArchiveError::UnsafeEntry { name: name.to_owned(), reason };
    if name.is_empty() {
        return Err(unsafe_entry("empty path"));
    }
    if name.contains('\\') || name.contains('\0') {
        return Err(unsafe_entry("backslash or NUL in path"));
    }
    let mut out = PathBuf::new();
    for component in Path::new(name).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir => return Err(unsafe_entry("parent directory component")),
            Component::RootDir | Component::Prefix(_) => return Err(unsafe_entry("absolute path")),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(unsafe_entry("path names the root itself"));
    }
    Ok(out)
}

/// Lexically resolves `link_target` against the directory of `link_rel` (both relative to the root). Returns the
/// resolved relative path, or an error if the target is absolute or climbs above the root.
pub fn resolve_link(link_rel: &Path, link_target: &str) -> Result<PathBuf, ArchiveError> {
    let unsafe_link =
        |reason: &'static str| ArchiveError::UnsafeEntry { name: link_rel.display().to_string(), reason };
    if link_target.is_empty() || link_target.contains('\\') || link_target.contains('\0') {
        return Err(unsafe_link("invalid link target"));
    }
    let mut resolved: Vec<&std::ffi::OsStr> =
        link_rel.parent().map_or_else(Vec::new, |p| p.components().filter_map(normal).collect());
    for component in Path::new(link_target).components() {
        match component {
            Component::Normal(part) => resolved.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if resolved.pop().is_none() {
                    return Err(unsafe_link("link escapes the archive root"));
                }
            }
            Component::RootDir | Component::Prefix(_) => return Err(unsafe_link("absolute link target")),
        }
    }
    if resolved.is_empty() {
        return Err(unsafe_link("link points at the root itself"));
    }
    Ok(resolved.iter().collect())
}

fn normal(c: Component<'_>) -> Option<&std::ffi::OsStr> {
    match c {
        Component::Normal(part) => Some(part),
        _ => None,
    }
}
