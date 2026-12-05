//! Acceptance test 1 (protocol part) and the protocol golden files of GIT0: every git request and response body
//! round-trips through `serde_json`, and two bodies match committed golden files byte for byte.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_protocol::api::*;
use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

fn repo() -> RepoRef {
    RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
}

fn status() -> RepoStatus {
    RepoStatus {
        root: "/repo".to_owned(),
        head: HeadInfo {
            branch: Some("main".to_owned()),
            oid: None,
            detached: false,
            unborn: true,
            upstream: None,
            ahead: None,
            behind: None,
        },
        entries: vec![],
        operation: None,
        truncated: false,
        revision: 0,
    }
}

fn commit() -> CommitInfo {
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

// Test 1, protocol part: every body of section 6 round-trips.
#[test]
fn every_protocol_body_round_trips() {
    round_trip(&repo());
    round_trip(&GitRepoRequest { repo: repo() });
    round_trip(&GitInitRequest { repo: repo(), initial_branch: Some("main".to_owned()) });
    round_trip(&GitStatusRequest { repo: repo(), all_untracked: true });
    round_trip(&GitStatusResponse { status: status() });
    round_trip(&GitInfoResponse {
        installed: true,
        version: Some("2.45.0".to_owned()),
        too_old: false,
        min_version: "2.30".to_owned(),
    });
    round_trip(&GitDiffFilesRequest {
        repo: repo(),
        scope: DiffScope::WorkTree,
        ignore_whitespace: Some(true),
    });
    round_trip(&GitDiffFileRequest {
        repo: repo(),
        scope: DiffScope::Head,
        path: "a".to_owned(),
        context: Some(3),
        ignore_whitespace: None,
    });
    round_trip(&GitBlobRequest { repo: repo(), rev: BlobRev::Head, path: "a".to_owned() });
    round_trip(&GitPathsRequest { repo: repo(), paths: vec!["a".to_owned()] });
    round_trip(&GitHunksRequest {
        repo: repo(),
        scope: DiffScope::WorkTree,
        path: "a".to_owned(),
        token: "t".to_owned(),
        hunks: vec![0, 2],
        confirm: true,
    });
    round_trip(&GitDiscardRequest {
        repo: repo(),
        paths: vec!["a".to_owned()],
        confirm: true,
        include_untracked: true,
    });
    round_trip(&GitDiscardResponse {
        performed: true,
        files: vec![],
        untracked: vec![],
        status: Some(status()),
    });
    round_trip(&GitCommitRequest {
        repo: repo(),
        message: "m".to_owned(),
        paths: vec![],
        amend: false,
        allow_empty: true,
        signoff: true,
    });
    round_trip(&GitCommitResponse { oid: "abc".to_owned(), committed_files: 2, status: status() });
    round_trip(&GitCommitMessageRequest {
        repo: repo(),
        paths: vec![],
        agent_id: Some(AgentId::new("claude-code")),
        request_id: "req-00000001".to_owned(),
    });
    round_trip(&GitCommitMessageResponse { message: "m".to_owned(), truncated_files: vec!["a".to_owned()] });
    round_trip(&GitCommitMessageCancel { request_id: "req-00000001".to_owned() });
    round_trip(&GitLogRequest {
        repo: repo(),
        rev: None,
        path: Some("a".to_owned()),
        author: None,
        offset: 0,
        limit: 50,
    });
    round_trip(&GitRevRequest { repo: repo(), rev: "HEAD".to_owned() });
    round_trip(&GitResetRequest {
        repo: repo(),
        rev: "HEAD~1".to_owned(),
        mode: ResetMode::Mixed,
        confirm: false,
    });
    round_trip(&GitResetResponse {
        performed: false,
        lost_files: vec![],
        lost_commits: vec![commit()],
        status: None,
    });
    round_trip(&GitBranchCreateRequest { repo: repo(), name: "b".to_owned(), start: None, checkout: true });
    round_trip(&GitCheckoutRequest { repo: repo(), target: "b".to_owned(), stash_first: true });
    round_trip(&GitCheckoutResponse { status: status(), worktree_path: Some("/wt".to_owned()) });
    round_trip(&GitBranchDeleteRequest { repo: repo(), name: "b".to_owned(), force: false, confirm: true });
    round_trip(&GitBranchDeleteResponse { performed: true, unmerged_commits: vec![] });
    round_trip(&GitStashPushRequest {
        repo: repo(),
        message: None,
        include_untracked: true,
        keep_index: false,
    });
    round_trip(&GitStashRefRequest { repo: repo(), index: 0 });
    round_trip(&GitStashDropRequest { repo: repo(), index: 1, confirm: true });
    round_trip(&GitConfirmRequest { repo: repo(), confirm: true });
    round_trip(&GitStashDropResponse { performed: false, entries: vec![] });
    round_trip(&GitWorktreeAddRequest {
        repo: repo(),
        branch: "b".to_owned(),
        new_branch: true,
        start: None,
        path: None,
    });
    round_trip(&GitWorktreeRef { repo: repo(), path: "/wt".to_owned() });
    round_trip(&GitWorktreeRemoveRequest {
        repo: repo(),
        path: "/wt".to_owned(),
        force: true,
        confirm: true,
    });
    round_trip(&GitWorktreeRemoveResponse { performed: true, dirty_files: vec![], removed_project: None });
    round_trip(&GitMergeRequest { repo: repo(), rev: "feature".to_owned(), no_ff: true, squash: false });
    round_trip(&GitRebaseRequest { repo: repo(), onto: "main".to_owned() });
    round_trip(&GitOperationRef { repo: repo(), operation: OperationKind::Merge });
    round_trip(&GitOperationResponse {
        completed: false,
        conflicts: vec![ConflictFile { path: "a".to_owned(), kind: ConflictKind::BothModified }],
        message: "conflict".to_owned(),
        status: status(),
    });
    round_trip(&GitConflictRef { repo: repo(), path: "a".to_owned() });
    round_trip(&GitConflictResolveRequest {
        repo: repo(),
        path: "a".to_owned(),
        token: "t".to_owned(),
        text: "x".to_owned(),
    });
    round_trip(&GitConflictSideRequest { repo: repo(), path: "a".to_owned(), side: ConflictSide::Theirs });
}

/// Test 2, protocol part: golden files of the protocol bodies.
#[test]
fn golden_repo_ref_matches() {
    let text = include_str!("golden_git/repo_ref.json");
    let value: Vec<RepoRef> = serde_json::from_str(text).unwrap();
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "repo_ref.json does not re-serialise byte for byte");
}

#[test]
fn golden_git_commit_request_matches() {
    let text = include_str!("golden_git/git_commit_request.json");
    let value: GitCommitRequest = serde_json::from_str(text).unwrap();
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "git_commit_request.json does not re-serialise byte for byte");
}
