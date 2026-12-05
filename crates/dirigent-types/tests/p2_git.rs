//! Acceptance tests 1, 2, 3 and 4 of GIT0 (P2 plan part 3, sections 5 and 6): round trips of every type, golden
//! files for the wire form, and the settings compatibility and validation rules.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Serialises `value`, decodes it again and checks that the result is equal.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

fn sample_hunk() -> Hunk {
    Hunk {
        id: 0,
        old_start: 1,
        old_lines: 2,
        new_start: 1,
        new_lines: 2,
        heading: "fn main".to_owned(),
        lines: vec![DiffLine {
            kind: LineKind::Added,
            old_no: None,
            new_no: Some(2),
            text: "x".to_owned(),
            no_newline: false,
        }],
    }
}

fn sample_file_diff() -> FileDiff {
    FileDiff {
        path: "a.rs".to_owned(),
        old_path: None,
        status: FileStatus::Modified,
        binary: false,
        submodule: false,
        old_mode: None,
        new_mode: None,
        similarity: None,
        additions: 1,
        deletions: 0,
        hunks: vec![sample_hunk()],
        truncated: false,
        token: "t".to_owned(),
    }
}

fn sample_model() -> MergeModel {
    MergeModel {
        chunks: vec![MergeChunk {
            kind: ChunkKind::Conflict,
            base: vec!["b\n".to_owned()],
            ours: vec!["o\n".to_owned()],
            theirs: vec!["t\n".to_owned()],
        }],
    }
}

fn repo_status() -> RepoStatus {
    RepoStatus {
        root: "/repo".to_owned(),
        head: HeadInfo {
            branch: Some("main".to_owned()),
            oid: Some("abc".to_owned()),
            detached: false,
            unborn: false,
            upstream: None,
            ahead: None,
            behind: None,
        },
        entries: vec![],
        operation: None,
        truncated: false,
        revision: 1,
    }
}

fn commit_info() -> CommitInfo {
    CommitInfo {
        oid: "abc".to_owned(),
        parents: vec![],
        author_name: "A".to_owned(),
        author_email: "a@example.invalid".to_owned(),
        time_s: 0,
        subject: "s".to_owned(),
        refs: vec![],
    }
}

// Test 1: every type of sections 5 and 6 round-trips through serde_json.
#[test]
fn every_type_round_trips() {
    round_trip(&LineKind::Context);
    round_trip(&sample_hunk().lines[0]);
    round_trip(&sample_hunk());
    round_trip(&FileStatus::Renamed);
    round_trip(&sample_file_diff());
    round_trip(&DiffFileEntry {
        path: "a".to_owned(),
        old_path: Some("b".to_owned()),
        status: FileStatus::Renamed,
        binary: false,
        additions: 0,
        deletions: 0,
    });
    round_trip(&DiffFiles { files: vec![], truncated: false, total_additions: 0, total_deletions: 0 });
    round_trip(&Span { start: 0, end: 3 });
    round_trip(&ChunkKind::Both);
    round_trip(&MergeChunk {
        kind: ChunkKind::Stable,
        base: vec!["x\n".to_owned()],
        ours: vec![],
        theirs: vec![],
    });
    round_trip(&sample_model());
    round_trip(&ChunkChoice::Custom { text: "t".to_owned() });
    round_trip(&ResultSpan { chunk: 0, start_line: 0, end_line: 2 });
    round_trip(&Composed { text: "x".to_owned(), unresolved: vec![0], spans: vec![] });
    round_trip(&ConflictKind::AddedByThem);
    round_trip(&ConflictFile { path: "a".to_owned(), kind: ConflictKind::BothModified });
    round_trip(&ConflictList { operation: Some(OperationKind::Rebase), files: vec![] });
    round_trip(&ConflictModel {
        path: "a".to_owned(),
        kind: ConflictKind::BothModified,
        token: "t".to_owned(),
        ours_label: "HEAD".to_owned(),
        theirs_label: "f".to_owned(),
        base_label: "base".to_owned(),
        crlf: false,
        final_newline: true,
        whole_file_only: Some(WholeFileReason::Binary),
        model: None,
    });
    round_trip(&WholeFileReason::TooLarge);
    round_trip(&ConflictSide::Delete);
    round_trip(&HeadInfo {
        branch: None,
        oid: None,
        detached: true,
        unborn: true,
        upstream: Some("origin/main".to_owned()),
        ahead: Some(1),
        behind: Some(2),
    });
    round_trip(&StatusEntry {
        path: "a".to_owned(),
        orig_path: None,
        index: Some(FileStatus::Added),
        worktree: None,
        conflict: None,
        untracked: true,
    });
    round_trip(&OperationKind::Merge);
    round_trip(&repo_status());
    round_trip(&BranchInfo {
        name: "main".to_owned(),
        oid: "abc".to_owned(),
        upstream: None,
        current: true,
        worktree: None,
    });
    round_trip(&BranchList { current: Some("main".to_owned()), local: vec![], remote: vec![] });
    round_trip(&commit_info());
    round_trip(&LogPage { commits: vec![commit_info()], has_more: false });
    round_trip(&StashEntry {
        index: 0,
        oid: "o".to_owned(),
        message: "m".to_owned(),
        branch: "b".to_owned(),
        time_s: 1,
    });
    round_trip(&StashList { entries: vec![] });
    round_trip(&WorktreeInfo {
        path: "/wt".to_owned(),
        branch: Some("b".to_owned()),
        oid: None,
        detached: false,
        main: false,
        locked: false,
        prunable: false,
        project_id: Some(ProjectId::new("p2")),
    });
    round_trip(&WorktreeList { worktrees: vec![] });
    round_trip(&BlobContent {
        path: "a".to_owned(),
        size: 3,
        binary: false,
        truncated: false,
        text: Some("abc".to_owned()),
        image_base64: None,
        mime: None,
    });
    round_trip(&DiffScope::Stash { index: 1 });
    round_trip(&BlobRev::Stage { stage: 3 });
    round_trip(&GitAuthor { name: "A".to_owned(), email: "a@example.invalid".to_owned() });
    round_trip(&GitSettings::default());
    round_trip(&DiffViewMode::Inline);
    round_trip(&GitEvent::Changed {
        root: "/r".to_owned(),
        head: true,
        index: false,
        refs: false,
        operation: false,
        revision: 9,
    });
    round_trip(&GlobalEvent::Git(GitEvent::Changed {
        root: "/r".to_owned(),
        head: false,
        index: true,
        refs: false,
        operation: false,
        revision: 1,
    }));
}
