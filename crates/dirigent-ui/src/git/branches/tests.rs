//! Native tests of the branch rules and the request bodies of the Branches tab (GIT29).

use dirigent_protocol::api::RepoRef;
use dirigent_types::{BranchInfo, BranchList, ProjectId};
use serde_json::{Value, json};

use super::vm::{self, BranchAction};
use super::{request_delete, request_merge, request_rebase};
use crate::git::api::request_checkout;

fn branch(name: &str, current: bool, worktree: Option<&str>) -> BranchInfo {
    BranchInfo {
        name: name.into(),
        oid: "abc1234".into(),
        upstream: None,
        current,
        worktree: worktree.map(Into::into),
    }
}

fn names(list: &[BranchInfo]) -> Vec<&str> {
    list.iter().map(|b| b.name.as_str()).collect()
}

fn project() -> RepoRef {
    RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
}

fn body<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("request bodies serialize")
}

#[test]
fn valid_new_name_accepts_and_rejects() {
    assert!(vm::valid_new_name("feature/x-1").is_ok());
    assert!(vm::valid_new_name("ü").is_ok());
    assert!(vm::valid_new_name(&"a".repeat(200)).is_ok());
    let long = "a".repeat(201);
    for bad in ["", "-x", ".x", "a..b", "a b", "x.lock", "a/", "@{x}", "a~b", "a\nb", long.as_str()] {
        assert!(vm::valid_new_name(bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn sections_put_the_current_branch_first() {
    let list = BranchList {
        current: Some("main".into()),
        local: vec![branch("dev", false, None), branch("main", true, None)],
        remote: vec![branch("origin/dev", false, None)],
    };
    let sections = vm::sections(&list);
    assert_eq!(sections[0].title, "Local");
    assert_eq!(names(&sections[0].branches), ["main", "dev"]);
    assert_eq!(sections[1].title, "Remote");
    assert_eq!(names(&sections[1].branches), ["origin/dev"]);
}

#[test]
fn row_actions_follow_the_branch_state() {
    use BranchAction::{Checkout, Delete, Merge, OpenWorktree, Rebase};
    // The current branch offers nothing: it is already checked out here.
    assert_eq!(vm::row_actions(&branch("main", true, None), true), Vec::<BranchAction>::new());
    assert_eq!(vm::row_actions(&branch("main", true, Some("/w/main")), true), Vec::<BranchAction>::new());
    // Another local branch can be checked out, merged, rebased onto or deleted.
    assert_eq!(vm::row_actions(&branch("dev", false, None), false), vec![Checkout, Merge, Rebase, Delete]);
    // A branch held by another worktree can be checked out (git answers with the path) or opened, never deleted.
    assert_eq!(
        vm::row_actions(&branch("wt", false, Some("/w/a")), false),
        vec![Checkout, Merge, Rebase, OpenWorktree]
    );
    // Remote rows only offer checkout.
    assert_eq!(vm::remote_actions(), vec![Checkout]);
}

#[test]
fn checkout_bodies_with_and_without_stash_first() {
    let plain = body(&request_checkout(project(), "dev".to_owned(), false));
    assert_eq!(
        plain,
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "target": "dev", "stash_first": false})
    );
    let stashed = body(&request_checkout(project(), "dev".to_owned(), true));
    assert_eq!(stashed["stash_first"], json!(true));
    assert_eq!(stashed["target"], json!("dev"));
}

#[test]
fn delete_body_golden() {
    let preview = body(&request_delete(project(), "dev".to_owned(), false, false));
    assert_eq!(
        preview,
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "name": "dev", "force": false, "confirm": false})
    );
    let forced = body(&request_delete(project(), "dev".to_owned(), true, true));
    assert_eq!(forced["force"], json!(true));
    assert_eq!(forced["confirm"], json!(true));
}

#[test]
fn merge_and_rebase_body_goldens() {
    assert_eq!(
        body(&request_merge(project(), "dev".to_owned())),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "rev": "dev", "no_ff": false, "squash": false})
    );
    assert_eq!(
        body(&request_rebase(project(), "dev".to_owned())),
        json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "onto": "dev"})
    );
}
