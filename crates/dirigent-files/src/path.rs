//! Conversion of validated workspace paths to platform paths, and the containment check.

use std::path::{Path, PathBuf};

use dirigent_types::WorkspacePath;

/// The platform path of a validated workspace path: one component per `/`-separated segment.
///
/// [`WorkspacePath`] has already rejected `..`, `.`, empty components, absolute and drive-prefixed paths.
#[must_use]
pub fn to_relative(p: &WorkspacePath) -> PathBuf {
    p.as_str().split('/').collect()
}

/// `true` when `candidate` is `root` or lies below it.
///
/// The comparison is by path components, never by string prefix, so `/x/root-evil` is not below `/x/root`.
#[must_use]
pub fn is_within(candidate: &Path, root: &Path) -> bool {
    candidate.starts_with(root)
}
