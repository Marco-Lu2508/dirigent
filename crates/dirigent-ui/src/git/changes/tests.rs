//! Native tests of the Changes tab rules (acceptance tests 1 to 3 and 6).

use dirigent_types::{DiffScope, FileStatus, StatusEntry};

use super::vm::{
    FileAction, GroupKind, Row, actions, index_of, label, mounted, next_selection, rows, scope_for,
    status_letter,
};
use crate::git::state::{Groups, Selection};

fn entry(path: &str, index: Option<FileStatus>, worktree: Option<FileStatus>) -> StatusEntry {
    StatusEntry { path: path.to_owned(), orig_path: None, index, worktree, conflict: None, untracked: false }
}

fn sample_groups() -> Groups {
    let mut conflict = entry("c.rs", None, None);
    conflict.conflict = Some(dirigent_types::ConflictKind::BothModified);
    Groups {
        conflicts: Vec::new(),
        staged: vec![
            entry("s1.rs", Some(FileStatus::Modified), None),
            entry("s2.rs", Some(FileStatus::Added), None),
        ],
        unstaged: vec![entry("u1.rs", None, Some(FileStatus::Modified))],
        untracked: Vec::new(),
    }
}

#[test]
fn rows_headings_in_order_without_untracked() {
    let mut groups = sample_groups();
    groups.conflicts.push(conflict_entry());
    let out = rows(&groups);
    let headings: Vec<(&str, usize)> = out
        .iter()
        .filter_map(|row| match row {
            Row::Heading { title, count, .. } => Some((*title, *count)),
            Row::File { .. } => None,
        })
        .collect();
    assert_eq!(headings, vec![("Conflicts", 1), ("Staged changes", 2), ("Changes", 1)]);
}

fn conflict_entry() -> StatusEntry {
    let mut conflict = entry("c.rs", None, None);
    conflict.conflict = Some(dirigent_types::ConflictKind::BothModified);
    conflict
}

#[test]
fn status_letter_label_actions_and_scope_tables() {
    let rename = StatusEntry {
        path: "new.rs".to_owned(),
        orig_path: Some("old.rs".to_owned()),
        index: Some(FileStatus::Renamed),
        worktree: None,
        conflict: None,
        untracked: false,
    };
    assert_eq!(status_letter(&rename, GroupKind::Staged), 'R');
    assert_eq!(status_letter(&rename, GroupKind::Conflict), 'U');
    assert_eq!(status_letter(&rename, GroupKind::Untracked), '?');
    assert_eq!(status_letter(&entry("a", None, Some(FileStatus::Deleted)), GroupKind::Unstaged), 'D');
    assert_eq!(label(&rename), "old.rs → new.rs");
    assert_eq!(label(&entry("a.rs", None, None)), "a.rs");
    let added = entry("a.rs", Some(FileStatus::Added), None);
    assert_eq!(actions(&added, GroupKind::Staged), &[FileAction::Unstage, FileAction::Discard]);
    assert_eq!(actions(&rename, GroupKind::Staged), &[FileAction::Unstage]);
    assert_eq!(actions(&rename, GroupKind::Conflict), &[FileAction::Open]);
    let plain = entry("u.rs", None, None);
    assert_eq!(
        actions(&plain, GroupKind::Untracked),
        &[FileAction::Stage, FileAction::Discard, FileAction::Ignore]
    );
    assert_eq!(actions(&plain, GroupKind::Unstaged), &[FileAction::Stage, FileAction::Discard]);
    assert_eq!(scope_for(GroupKind::Staged), DiffScope::Staged);
    assert_eq!(scope_for(GroupKind::Unstaged), DiffScope::WorkTree);
    assert_eq!(scope_for(GroupKind::Untracked), DiffScope::WorkTree);
}

#[test]
fn next_selection_moves_skips_headings_and_stops_at_ends() {
    let out = rows(&sample_groups());
    // Layout: 0 heading, 1 s1, 2 s2, 3 heading, 4 u1.
    let down = next_selection(&out, Some(2), 'j').map(|s| s.path);
    assert_eq!(down.as_deref(), Some("u1.rs"), "j skips the Changes heading");
    let up = next_selection(&out, Some(4), 'k').map(|s| s.path);
    assert_eq!(up.as_deref(), Some("s2.rs"), "k skips the Changes heading");
    assert_eq!(next_selection(&out, Some(4), 'j'), None, "stops at the last file");
    assert_eq!(next_selection(&out, Some(1), 'k'), None, "stops at the first file");
    assert_eq!(next_selection(&out, None, 'j').map(|s| s.path).as_deref(), Some("s1.rs"));
    assert_eq!(next_selection(&out, Some(1), 'x'), None);
}

#[test]
fn selection_of_staged_row_uses_index_scope() {
    let out = rows(&sample_groups());
    let staged = next_selection(&out, None, 'j').expect("a file row");
    assert_eq!(staged.scope, DiffScope::Staged);
    let sel = Selection { scope: DiffScope::Staged, path: "s2.rs".to_owned() };
    assert_eq!(index_of(&out, &sel), Some(2));
}

#[test]
fn long_list_mounts_a_window_of_at_most_sixty_rows() {
    let range = mounted(5000, 0.0, 600.0);
    assert!(range.len() <= 60, "mounted {} rows", range.len());
    assert_eq!(range.start, 0);
    let middle = mounted(5000, 28.0 * 2000.0, 600.0);
    assert!(middle.contains(&2000) && middle.len() <= 60);
    assert_eq!(mounted(10, 0.0, 600.0), 0..10, "short lists mount in full");
}
