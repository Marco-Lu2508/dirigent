//! Native tests of the worktree rules and the request bodies of the Worktrees tab (GIT30).

use dirigent_protocol::api::RepoRef;
use dirigent_types::{ProjectId, WorktreeInfo};
use serde_json::json;

use super::vm::{self, WtAction};
use super::{request_add, request_list, request_open, request_remove};

fn wt(path: &str, branch: Option<&str>, main: bool, locked: bool, project: Option<&str>) -> WorktreeInfo {
    WorktreeInfo {
        path: path.into(),
        branch: branch.map(Into::into),
        oid: Some("abcdef1234567".into()),
        detached: branch.is_none(),
        main,
        locked,
        prunable: false,
        project_id: project.map(ProjectId::new),
    }
}

fn project() -> RepoRef {
    RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
}

#[test]
fn label_and_row_actions_follow_the_tree_kind() {
    // Label: branch, detached with a short oid, and the `(main)` suffix.
    assert_eq!(vm::label(&wt("/w/a", Some("feat/x"), false, false, None)), "feat/x");
    assert_eq!(vm::label(&wt("/w/b", None, false, false, None)), "(detached) abcdef1");
    assert_eq!(vm::label(&wt("/w/main", Some("main"), true, false, None)), "main (main)");
    // Row actions: main has no Remove, locked has no Remove, unregistered offers Open, registered does not.
    assert_eq!(
        vm::row_actions(&wt("/w/main", Some("main"), true, false, Some("p1"))),
        vec![WtAction::Switch]
    );
    assert_eq!(vm::row_actions(&wt("/w/lock", Some("x"), false, true, Some("p2"))), vec![WtAction::Switch]);
    assert_eq!(
        vm::row_actions(&wt("/w/new", Some("x"), false, false, None)),
        vec![WtAction::Open, WtAction::Switch, WtAction::Remove]
    );
    assert_eq!(
        vm::row_actions(&wt("/w/reg", Some("x"), false, false, Some("p2"))),
        vec![WtAction::Switch, WtAction::Remove]
    );
}

#[test]
fn slug_matches_the_default_worktree_dir_table() {
    // The same table as GIT12 test 5 (`default_worktree_dir` in dirigent-git/tests/worktree.rs). Change both together.
    assert_eq!(vm::slug("feat/login page"), "feat-login-page");
    assert_eq!(vm::slug(".."), "wt");
    assert_eq!(vm::slug("---"), "wt");
    assert_eq!(vm::slug("ü/x"), "x");
    assert_eq!(vm::slug(&"a".repeat(100)), "a".repeat(60));
}

#[test]
fn add_valid_accepts_a_plain_name_and_refuses_bad_ones() {
    assert_eq!(vm::add_valid("feat/x", true), Ok(()));
    assert!(vm::add_valid("-x", true).is_err());
    assert!(vm::add_valid("a..b", false).is_err());
    assert!(vm::add_valid("", true).is_err());
}

#[test]
fn switch_plan_covers_unregistered_own_and_other_trees() {
    let current = ProjectId::new("p1");
    let unregistered = vm::switch_plan(&wt("/w/u", Some("u"), false, false, None), Some(&current));
    assert!(unregistered.needs_open);
    let own = vm::switch_plan(&wt("/w/o", Some("o"), false, false, Some("p1")), Some(&current));
    assert!(own.same_project);
    assert!(!own.needs_open);
    let other = vm::switch_plan(&wt("/w/r", Some("r"), false, false, Some("p2")), Some(&current));
    assert!(!other.needs_open);
    assert!(!other.same_project);
}

#[test]
fn request_bodies_match_golden_json() {
    assert_eq!(
        serde_json::to_value(request_list(project())).unwrap(),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}})
    );
    assert_eq!(
        serde_json::to_value(request_add(project(), "feat/x".into(), true, None, None)).unwrap(),
        json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "branch": "feat/x", "new_branch": true, "start": null, "path": null
        })
    );
    assert_eq!(
        serde_json::to_value(request_open(project(), "/w/x".into())).unwrap(),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "path": "/w/x"})
    );
    assert_eq!(
        serde_json::to_value(request_remove(project(), "/w/x".into(), false, false)).unwrap(),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "path": "/w/x", "force": false, "confirm": false})
    );
    assert_eq!(
        serde_json::to_value(request_remove(project(), "/w/x".into(), true, true)).unwrap(),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "path": "/w/x", "force": true, "confirm": true})
    );
}
