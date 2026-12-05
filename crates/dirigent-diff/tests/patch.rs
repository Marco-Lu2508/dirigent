//! Parser and builder tests against hand-written fixtures, synthetic inputs and error cases.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use dirigent_diff::patch::{PatchError, PatchLimits, hunk_patch, parse_patch};
use dirigent_types::diff::{FileDiff, FileStatus, LineKind};

const FIXTURES: [(&str, &str); 6] = [
    ("quoted_path", include_str!("fixtures/patches/quoted_path.patch")),
    ("copy", include_str!("fixtures/patches/copy.patch")),
    ("git_binary", include_str!("fixtures/patches/git_binary.patch")),
    ("submodule", include_str!("fixtures/patches/submodule.patch")),
    ("two_hunks_headings", include_str!("fixtures/patches/two_hunks_headings.patch")),
    ("no_newline_both", include_str!("fixtures/patches/no_newline_both.patch")),
];

fn limits() -> PatchLimits {
    PatchLimits { max_files: 5000, max_lines: 50000 }
}

fn parse_one(text: &str) -> FileDiff {
    let parsed = parse_patch(text, &limits()).expect("fixture parses");
    assert_eq!(parsed.files.len(), 1, "one file expected");
    parsed.files.into_iter().next().expect("one file")
}

#[test]
fn quoted_path_is_unquoted_with_tab() {
    let file = parse_one(FIXTURES[0].1);
    assert_eq!(file.path, "tab\tname.txt");
    assert_eq!(file.old_path, None);
    assert_eq!(file.status, FileStatus::Modified);
    assert_eq!((file.additions, file.deletions), (1, 1));
    assert_eq!(file.hunks.len(), 1);
}

#[test]
fn copy_sets_old_path_similarity_and_status() {
    let file = parse_one(FIXTURES[1].1);
    assert_eq!(file.status, FileStatus::Copied);
    assert_eq!(file.old_path.as_deref(), Some("src/a.rs"));
    assert_eq!(file.path, "src/b.rs");
    assert_eq!(file.similarity, Some(90));
    assert_eq!((file.additions, file.deletions), (1, 1));
}

#[test]
fn git_binary_has_no_hunks() {
    let file = parse_one(FIXTURES[2].1);
    assert!(file.binary);
    assert_eq!(file.hunks.len(), 0);
    assert_eq!(file.status, FileStatus::Added);
    assert_eq!(file.path, "x.bin");
}

#[test]
fn submodule_bump_has_no_hunks_and_no_counts() {
    let file = parse_one(FIXTURES[3].1);
    assert!(file.submodule);
    assert_eq!(file.hunks.len(), 0);
    assert_eq!((file.additions, file.deletions), (0, 0));
    assert_eq!(file.path, "vendor/lib");
}

#[test]
fn two_hunks_keep_headings_and_ids() {
    let file = parse_one(FIXTURES[4].1);
    assert_eq!(file.hunks.len(), 2);
    assert_eq!(file.hunks[0].id, 0);
    assert_eq!(file.hunks[0].heading, "fn first()");
    assert_eq!(file.hunks[1].id, 1);
    assert_eq!(file.hunks[1].heading, "fn second() -> u32");
    assert_eq!((file.additions, file.deletions), (2, 2));
    let removed = &file.hunks[0].lines[1];
    assert_eq!((removed.kind, removed.old_no, removed.new_no), (LineKind::Removed, Some(2), None));
    assert_eq!(file.hunks[1].lines[2].new_no, Some(11));
}

#[test]
fn no_newline_marker_sets_flag_on_both_sides() {
    let file = parse_one(FIXTURES[5].1);
    let lines = &file.hunks[0].lines;
    assert_eq!(lines.len(), 2);
    assert!(lines[0].no_newline, "removed line");
    assert!(lines[1].no_newline, "added line");
    assert_eq!(lines[0].text, "old");
    assert_eq!(lines[1].text, "new");
}

#[test]
fn unknown_hunk_id_is_rejected() {
    let file = parse_one(FIXTURES[4].1);
    assert_eq!(hunk_patch(&file, &[9]), Err(PatchError::UnknownHunk(9)));
    assert_eq!(hunk_patch(&file, &[]), Err(PatchError::UnknownHunk(u32::MAX)));
}

#[test]
fn binary_file_is_not_text() {
    let file = parse_one(FIXTURES[2].1);
    assert_eq!(hunk_patch(&file, &[0]), Err(PatchError::NotText));
}

#[test]
fn builder_writes_only_chosen_hunk() {
    let file = parse_one(FIXTURES[4].1);
    let text = hunk_patch(&file, &[1]).expect("builds");
    assert!(text.starts_with("diff --git a/main.rs b/main.rs\n--- a/main.rs\n+++ b/main.rs\n"));
    assert!(text.contains("@@ -10,2 +10,2 @@ fn second() -> u32\n"));
    assert!(!text.contains("fn first()"));
}
