//! Native tests of the stash rules and the request bodies of the Stash tab (GIT29).

use dirigent_protocol::api::{GitOperationResponse, RepoRef};
use dirigent_types::{ConflictFile, ConflictKind, HeadInfo, ProjectId, RepoStatus, StashEntry};
use serde_json::{Value, json};

use super::vm;
use super::{build_push, request_clear, request_drop, request_ref};

fn entry(index: u32, message: &str) -> StashEntry {
    StashEntry { index, oid: "abc1234".into(), message: message.into(), branch: "main".into(), time_s: 0 }
}

fn project() -> RepoRef {
    RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
}

fn body<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("request bodies serialize")
}

fn status() -> RepoStatus {
    RepoStatus {
        root: "/r".into(),
        head: HeadInfo {
            branch: Some("main".into()),
            oid: None,
            detached: false,
            unborn: false,
            upstream: None,
            ahead: None,
            behind: None,
        },
        entries: Vec::new(),
        operation: None,
        truncated: false,
        revision: 0,
    }
}

fn operation(completed: bool, paths: &[&str], message: &str) -> GitOperationResponse {
    GitOperationResponse {
        completed,
        conflicts: paths
            .iter()
            .map(|p| ConflictFile { path: (*p).into(), kind: ConflictKind::BothModified })
            .collect(),
        message: message.into(),
        status: status(),
    }
}

#[test]
fn title_is_stash_index_and_message() {
    assert_eq!(vm::title(&entry(2, "wip")), "stash@{2}: wip");
    assert_eq!(vm::title(&entry(0, "")), "stash@{0}: ");
}

#[test]
fn can_push_limits_length_and_control_characters() {
    assert!(vm::can_push(&"a".repeat(500)));
    assert!(!vm::can_push(&"a".repeat(501)));
    // Length counts characters, not bytes: 500 two-byte characters are still allowed.
    assert!(vm::can_push(&"ü".repeat(500)));
    assert!(!vm::can_push("line one\nline two"));
    assert!(!vm::can_push("tab\there"));
    assert!(vm::can_push(""));
}

#[test]
fn push_body_golden_with_and_without_message() {
    let with = body(&build_push(project(), "wip", true, false));
    assert_eq!(
        with,
        json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "message": "wip",
            "include_untracked": true,
            "keep_index": false
        })
    );
    // A blank message is sent as null so git writes its own.
    let blank = body(&build_push(project(), "  ", false, true));
    assert_eq!(blank["message"], Value::Null);
    assert_eq!(blank["keep_index"], json!(true));
}

#[test]
fn drop_body_golden_preview_and_confirm() {
    let preview = body(&request_drop(project(), 1, false));
    assert_eq!(
        preview,
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "index": 1, "confirm": false})
    );
    assert_eq!(body(&request_drop(project(), 1, true))["confirm"], json!(true));
}

#[test]
fn ref_and_clear_bodies_golden() {
    assert_eq!(
        body(&request_ref(project(), 0)),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "index": 0})
    );
    assert_eq!(
        body(&request_clear(project(), false)),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "confirm": false})
    );
}

#[test]
fn merge_notice_lists_conflicts_only_when_not_completed() {
    assert_eq!(vm::merge_notice(&operation(true, &[], "ok")), None);
    assert_eq!(vm::merge_notice(&operation(true, &["a.rs"], "ok")), None);
    assert_eq!(
        vm::merge_notice(&operation(false, &["a.rs", "b.rs"], "conflict")),
        Some("Conflicts in: a.rs, b.rs".to_owned())
    );
    // Without listed conflicts the message from git is shown instead.
    assert_eq!(vm::merge_notice(&operation(false, &[], "stopped")), Some("stopped".to_owned()));
}
