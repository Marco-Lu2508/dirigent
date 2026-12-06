//! Pure state of the files tree: the listings loaded so far, the expanded directories, the flattened visible rows and
//! the virtualised window. A directory is listed once: collapsing and expanding it again reuses the listing.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use dirigent_types::{DirEntry, WorkspacePath};

use crate::editor::viewport::visible_range;

/// Height of one tree row in CSS pixels. The CSS of the tree must use the same value.
pub const ROW_HEIGHT_PX: f64 = 24.0;
/// Height of the tree viewport in CSS pixels.
pub const TREE_VIEWPORT_PX: f64 = 600.0;
/// Rows mounted above and below the visible range.
pub const TREE_OVERSCAN: u32 = 8;

/// Load state of one directory listing. The root directory has the key `""`.
#[derive(Debug, Clone, PartialEq)]
pub enum DirLoad {
    /// A `FILES_LIST` request is in flight.
    Loading,
    /// The entries as the server sorted them.
    Loaded(Vec<DirEntry>),
    /// The request failed; the message is shown and the next expand retries.
    Failed(String),
}

/// One visible row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow {
    /// Nesting depth; the entries of the root have depth 0.
    pub depth: usize,
    /// The entry the row shows.
    pub entry: DirEntry,
    /// `true` when the entry is a directory that is expanded.
    pub expanded: bool,
}

/// The tree model. It never calls the server: callers send the `FILES_LIST` request for every directory that
/// [`TreeState::toggle`] or [`TreeState::request`] returns, and report the answer with `set_loaded` or `set_failed`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TreeState {
    dirs: HashMap<String, DirLoad>,
    expanded: HashSet<String>,
}

impl TreeState {
    /// An empty tree: nothing loaded, nothing expanded.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Expands `dir` when it is collapsed, collapses it otherwise. Returns the directory to list when the expand
    /// needs a request: the listing is not loaded and not in flight.
    pub fn toggle(&mut self, dir: &str) -> Option<String> {
        if self.expanded.remove(dir) {
            return None;
        }
        self.expanded.insert(dir.to_owned());
        self.request(dir)
    }

    /// Asks for the listing of `dir` without expanding it (the root at start-up). Returns `dir` when a request must
    /// start. A loaded or loading listing is never requested again.
    pub fn request(&mut self, dir: &str) -> Option<String> {
        if let Some(DirLoad::Loading | DirLoad::Loaded(_)) = self.dirs.get(dir) {
            return None;
        }
        self.dirs.insert(dir.to_owned(), DirLoad::Loading);
        Some(dir.to_owned())
    }

    /// Stores the entries of `dir`.
    pub fn set_loaded(&mut self, dir: &str, entries: Vec<DirEntry>) {
        self.dirs.insert(dir.to_owned(), DirLoad::Loaded(entries));
    }

    /// Stores the failure of the listing of `dir`.
    pub fn set_failed(&mut self, dir: &str, message: String) {
        self.dirs.insert(dir.to_owned(), DirLoad::Failed(message));
    }

    /// Load state of `dir`, if it was ever requested.
    #[must_use]
    pub fn load_state(&self, dir: &str) -> Option<&DirLoad> {
        self.dirs.get(dir)
    }

    /// `true` when `dir` is expanded.
    #[must_use]
    pub fn is_expanded(&self, dir: &str) -> bool {
        self.expanded.contains(dir)
    }

    /// The visible rows in tree order: a directory's children follow it when it is expanded.
    #[must_use]
    pub fn rows(&self) -> Vec<TreeRow> {
        let mut out = Vec::new();
        self.push_children("", 0, &mut out);
        out
    }

    fn push_children(&self, dir: &str, depth: usize, out: &mut Vec<TreeRow>) {
        let Some(DirLoad::Loaded(entries)) = self.dirs.get(dir) else {
            return;
        };
        for entry in entries {
            let expanded = entry.is_dir && self.expanded.contains(entry.path.as_str());
            out.push(TreeRow { depth, entry: entry.clone(), expanded });
            if expanded {
                self.push_children(entry.path.as_str(), depth + 1, out);
            }
        }
    }
}

/// Indices of the rows to mount for `total` rows scrolled to `scroll_top`. At most 80 rows for any input, because
/// the viewport is fixed and the overscan is small.
#[must_use]
pub fn window(total: usize, scroll_top: f64) -> Range<usize> {
    let total = u32::try_from(total).unwrap_or(u32::MAX);
    let range = visible_range(total, scroll_top, TREE_VIEWPORT_PX, ROW_HEIGHT_PX, TREE_OVERSCAN);
    usize::try_from(range.start).unwrap_or(0)..usize::try_from(range.end).unwrap_or(0)
}

/// Child path of `dir` (the root is `""`) named `name`. `None` when the joined path is not a valid
/// [`WorkspacePath`] (for example the name contains a `/`, a backslash or is `..`).
#[must_use]
pub fn child_path(dir: &str, name: &str) -> Option<WorkspacePath> {
    let joined = if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") };
    WorkspacePath::new(&joined).ok()
}

#[cfg(test)]
mod tests {
    use dirigent_types::FileKind;

    use super::*;

    fn entry(dir: &str, name: &str, is_dir: bool) -> DirEntry {
        let path = child_path(dir, name).expect("valid test path");
        DirEntry { name: name.to_owned(), path, is_dir, size: 0, kind: FileKind::Text, ignored: false }
    }

    /// Stand-in for the caller of the tree: sends one `FILES_LIST` per returned directory, answers with `listing`.
    fn answer(tree: &mut TreeState, dir: &str, listing: Vec<DirEntry>, calls: &mut u32) {
        if tree.request(dir).is_some() {
            *calls += 1;
            tree.set_loaded(dir, listing);
        }
    }

    #[test]
    fn expanding_a_directory_lists_it_once() {
        let mut tree = TreeState::new();
        let mut calls = 0;
        answer(&mut tree, "", vec![entry("", "src", true)], &mut calls);
        // First expand: one request for `src`.
        let first = tree.toggle("src");
        assert_eq!(first.as_deref(), Some("src"));
        calls += 1;
        tree.set_loaded("src", vec![entry("src", "main.rs", false)]);
        // Collapse, then expand again: no second request.
        assert_eq!(tree.toggle("src"), None);
        assert_eq!(tree.toggle("src"), None);
        // The entries are still shown after the second expand.
        assert_eq!(tree.rows().len(), 2);
        // Root (1) plus `src` (1).
        assert_eq!(calls, 2);
    }

    #[test]
    fn a_failed_listing_is_retried_on_the_next_expand() {
        let mut tree = TreeState::new();
        assert_eq!(tree.toggle("broken").as_deref(), Some("broken"));
        tree.set_failed("broken", "boom".to_owned());
        assert_eq!(tree.toggle("broken"), None); // collapse
        assert_eq!(tree.toggle("broken").as_deref(), Some("broken")); // expand retries
    }

    #[test]
    fn rows_show_children_only_of_expanded_directories() {
        let mut tree = TreeState::new();
        tree.request("");
        tree.set_loaded("", vec![entry("", "a", true), entry("", "b.txt", false)]);
        assert_eq!(tree.rows().len(), 2);
        tree.toggle("a");
        tree.set_loaded("a", vec![entry("a", "c.txt", false)]);
        let rows = tree.rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].depth, 1);
        assert!(rows[0].expanded);
    }

    #[test]
    fn window_of_a_5000_entry_directory_has_at_most_80_rows() {
        for scroll in [0.0, 50.0, 12_345.6, 60_000.0, 99_999_999.0, f64::NAN, -10.0] {
            let range = window(5_000, scroll);
            assert!(range.len() <= 80, "scroll {scroll} mounted {} rows", range.len());
            assert!(range.end <= 5_000);
        }
    }

    #[test]
    fn window_of_a_5000_entry_tree_is_non_empty_and_moves_with_scroll() {
        let top = window(5_000, 0.0);
        let middle = window(5_000, 40_000.0);
        assert!(!top.is_empty());
        assert!(middle.start > top.start);
        // 40 000 px at 24 px per row is row 1666.
        assert!(middle.contains(&1_666));
    }

    #[test]
    fn child_path_rejects_hostile_names() {
        assert!(child_path("", "..").is_none());
        assert!(child_path("src", "a/../b").is_none());
        assert!(child_path("src", "x\\y").is_none());
        assert_eq!(child_path("src", "lib.rs").map(|p| p.0), Some("src/lib.rs".to_owned()));
    }
}
