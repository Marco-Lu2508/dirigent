//! Pure rules of the Changes tab: rows, labels, actions, selection and windowing. No DOM and no I/O.

use std::ops::Range;

use dirigent_types::{DiffScope, FileStatus, StatusEntry};

use crate::git::state::{Groups, Selection};
use crate::windowing;

/// Height of one row in CSS pixels.
pub const ROW_HEIGHT_PX: f64 = 28.0;

/// Which list a file row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    /// Conflicted entries.
    Conflict,
    /// Entries with an index change.
    Staged,
    /// Entries with a work-tree change.
    Unstaged,
    /// Untracked files.
    Untracked,
}

/// One line of the Changes list.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A group title with its entry count.
    Heading {
        /// Title shown above the group.
        title: &'static str,
        /// Number of entries in the group.
        count: usize,
        /// The group the heading belongs to.
        group: GroupKind,
    },
    /// One changed file.
    File {
        /// The entry the row shows.
        entry: StatusEntry,
        /// The group the entry is listed under.
        group: GroupKind,
    },
}

/// Buttons offered for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    /// Stage the file.
    Stage,
    /// Unstage the file.
    Unstage,
    /// Discard the file's changes (asks for confirmation).
    Discard,
    /// Open the merge editor.
    Open,
    /// Ignore the file. No git route exists for it yet, so the component never shows it.
    Ignore,
}

/// Flattens the groups into headings and file rows; empty groups add no heading.
#[must_use]
pub fn rows(groups: &Groups) -> Vec<Row> {
    let sections = [
        ("Conflicts", GroupKind::Conflict, &groups.conflicts),
        ("Staged changes", GroupKind::Staged, &groups.staged),
        ("Changes", GroupKind::Unstaged, &groups.unstaged),
        ("Untracked", GroupKind::Untracked, &groups.untracked),
    ];
    let mut out = Vec::new();
    for (title, group, list) in sections {
        if list.is_empty() {
            continue;
        }
        out.push(Row::Heading { title, count: list.len(), group });
        out.extend(list.iter().map(|entry| Row::File { entry: entry.clone(), group }));
    }
    out
}

/// The paths of one group, in list order.
#[must_use]
pub fn group_paths(groups: &Groups, group: GroupKind) -> Vec<String> {
    let list = match group {
        GroupKind::Conflict => &groups.conflicts,
        GroupKind::Staged => &groups.staged,
        GroupKind::Unstaged => &groups.unstaged,
        GroupKind::Untracked => &groups.untracked,
    };
    list.iter().map(|entry| entry.path.clone()).collect()
}

/// One letter of the status column: `U` conflict, `?` untracked, else the index or work-tree change.
#[must_use]
pub fn status_letter(entry: &StatusEntry, group: GroupKind) -> char {
    let letter = |status: &FileStatus| match status {
        FileStatus::Added => 'A',
        FileStatus::Modified => 'M',
        FileStatus::Deleted => 'D',
        FileStatus::Renamed => 'R',
        FileStatus::Copied => 'C',
        FileStatus::TypeChanged => 'T',
    };
    match group {
        GroupKind::Conflict => 'U',
        GroupKind::Untracked => '?',
        GroupKind::Staged => entry.index.as_ref().map_or('?', letter),
        GroupKind::Unstaged => entry.worktree.as_ref().map_or('?', letter),
    }
}

/// The file name as shown: `old → new` for renames, the path otherwise.
#[must_use]
pub fn label(entry: &StatusEntry) -> String {
    match &entry.orig_path {
        Some(old) => format!("{old} → {}", entry.path),
        None => entry.path.clone(),
    }
}

/// Buttons offered for a file of `group`. A staged file that was added also offers discard.
#[must_use]
pub fn actions(entry: &StatusEntry, group: GroupKind) -> &'static [FileAction] {
    match group {
        GroupKind::Conflict => &[FileAction::Open],
        GroupKind::Staged if entry.index == Some(FileStatus::Added) => {
            &[FileAction::Unstage, FileAction::Discard]
        }
        GroupKind::Staged => &[FileAction::Unstage],
        GroupKind::Unstaged => &[FileAction::Stage, FileAction::Discard],
        GroupKind::Untracked => &[FileAction::Stage, FileAction::Discard, FileAction::Ignore],
    }
}

/// The diff scope a file of the group is shown with: the index for staged files, the work tree otherwise.
#[must_use]
pub fn scope_for(group: GroupKind) -> DiffScope {
    match group {
        GroupKind::Staged => DiffScope::Staged,
        _ => DiffScope::WorkTree,
    }
}

/// Row index of the file that `selection` shows, if it is listed.
#[must_use]
pub fn index_of(rows: &[Row], selection: &Selection) -> Option<usize> {
    rows.iter().position(|row| {
        matches!(row, Row::File { entry, group }
            if entry.path == selection.path && scope_for(*group) == selection.scope)
    })
}

/// The selection after `j` (down) or `k` (up) from row `current`, skipping headings. `None` when the key is not
/// `j` or `k`, or when no file row lies further in that direction.
#[must_use]
pub fn next_selection(rows: &[Row], current: Option<usize>, key: char) -> Option<Selection> {
    let step: isize = match key {
        'j' => 1,
        'k' => -1,
        _ => return None,
    };
    let len = isize::try_from(rows.len()).ok()?;
    let mut index = match current {
        Some(i) => isize::try_from(i).ok()? + step,
        None if step > 0 => 0,
        None => len - 1,
    };
    while (0..len).contains(&index) {
        if let Some(Row::File { entry, group }) = rows.get(usize::try_from(index).ok()?) {
            return Some(Selection { scope: scope_for(*group), path: entry.path.clone() });
        }
        index += step;
    }
    None
}

/// Rows to mount for a list of `rows_total` rows. Lists up to the windowing threshold mount in full.
#[must_use]
pub fn mounted(rows_total: usize, scroll_top: f64, viewport: f64) -> Range<usize> {
    if rows_total <= windowing::WINDOW_THRESHOLD {
        return 0..rows_total;
    }
    let heights = vec![ROW_HEIGHT_PX; rows_total];
    windowing::compute(&heights, scroll_top, viewport, windowing::OVERSCAN).range
}
