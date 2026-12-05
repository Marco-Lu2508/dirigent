//! Steps 6 and 7 of the end-to-end script: a linked worktree that a session runs in, and a stash round trip around a
//! checkout with `stash_first`.

use std::path::Path;

use dirigent_protocol::routes;
use serde_json::json;

use super::helpers::{Session, save};

/// Step 6: `git/worktree/add`, then `git/worktree/open` registers it as a project; a session on it runs in the
/// worktree; `git/status` for the session reports the worktree branch; `git/worktree/remove` with `confirm` removes
/// the folder and unregisters the project.
pub async fn step6_worktree_lifecycle(s: &Session) {
    let info = s
        .ok(routes::GIT_WORKTREE_ADD, json!({ "repo": s.repo(), "branch": "wt-branch", "new_branch": true }))
        .await;
    let path = info["path"].as_str().expect("worktree path").to_owned();
    assert!(Path::new(&path).is_dir(), "the worktree folder exists");

    let opened = s.ok(routes::GIT_WORKTREE_OPEN, json!({ "repo": s.repo(), "path": path })).await;
    let project_id = opened["id"].as_str().expect("project id").to_owned();

    let (status, session) = s
        .raw(routes::CREATE_SESSION, json!({ "agent_id": "mock", "project_id": project_id, "cwd": path }))
        .await;
    assert_eq!(status, 200, "session on the worktree: {session}");
    assert_eq!(session["cwd"], path, "the session runs in the worktree");
    let session_ref = json!({ "type": "session", "session_id": session["id"], "worktree": null });
    let status_reply = s.ok(routes::GIT_STATUS, json!({ "repo": session_ref, "all_untracked": false })).await;
    assert_eq!(
        status_reply["status"]["head"]["branch"], "wt-branch",
        "the session reports the worktree branch"
    );

    let remove =
        |confirm: bool| json!({ "repo": s.repo(), "path": path, "force": false, "confirm": confirm });
    let (status, preview) = s.raw(routes::GIT_WORKTREE_REMOVE, remove(false)).await;
    assert_eq!(status, 200, "remove preview: {preview}");
    assert_eq!(preview["performed"], false, "the preview removes nothing");
    assert!(Path::new(&path).is_dir(), "the folder is still there after the preview");

    let removed = s.ok(routes::GIT_WORKTREE_REMOVE, remove(true)).await;
    assert_eq!(removed["performed"], true, "remove performed: {removed}");
    assert_eq!(removed["removed_project"], project_id, "the project is unregistered with the worktree");
    assert!(!Path::new(&path).exists(), "the worktree folder is gone");
    assert!(
        !s.fx().git(&["worktree", "list", "--porcelain"]).contains(&path),
        "git no longer lists the worktree"
    );
}

/// Step 7: a stash, then a second edit and a checkout with `stash_first`, the checkout back, and both stashes popped.
/// The result is committed, so the repository is clean for the last step.
pub async fn step7_stash_round_trip(s: &Session) {
    let edit = |line: usize, text: &str| {
        let base = std::fs::read_to_string(s.root().join("README.md")).expect("README");
        let mut lines: Vec<String> = base.lines().map(str::to_owned).collect();
        lines[line - 1].clone_from(&text.to_owned());
        lines.iter().fold(String::new(), |mut out, l| {
            out.push_str(l);
            out.push('\n');
            out
        })
    };
    save(s.fx(), "README.md", &edit(5, "stash five"));
    let _ = s.ok(routes::GIT_STASH_PUSH, json!({ "repo": s.repo(), "message": "wip" })).await;
    assert_eq!(s.fx().git(&["stash", "list", "--format=%s"]).lines().count(), 1, "one stash after the push");

    save(s.fx(), "README.md", &edit(8, "checkout eight"));
    let switched = s
        .ok(routes::GIT_CHECKOUT, json!({ "repo": s.repo(), "target": "feature", "stash_first": true }))
        .await;
    assert_eq!(switched["status"]["head"]["branch"], "feature", "switched with stash_first: {switched}");
    assert_eq!(
        s.fx().git(&["stash", "list", "--format=%s"]).lines().count(),
        2,
        "the switch stashed the edit"
    );

    let _ = s.ok(routes::GIT_CHECKOUT, json!({ "repo": s.repo(), "target": "main" })).await;
    let first = s.ok(routes::GIT_STASH_POP, json!({ "repo": s.repo(), "index": 0 })).await;
    assert_eq!(first["completed"], true, "pop of the switch stash: {first}");
    // git refuses a pop over local changes to the same file, so the restored edit is committed first.
    let _ = s
        .ok(
            routes::GIT_COMMIT,
            json!({ "repo": s.repo(), "message": "feat: switch edit", "paths": ["README.md"] }),
        )
        .await;
    let second = s.ok(routes::GIT_STASH_POP, json!({ "repo": s.repo(), "index": 0 })).await;
    assert_eq!(second["completed"], true, "pop of the wip stash: {second}");
    assert_eq!(s.fx().git(&["stash", "list", "--format=%s"]).lines().count(), 0, "no stash left");

    let _ = s
        .ok(
            routes::GIT_COMMIT,
            json!({ "repo": s.repo(), "message": "feat: stash round trip", "paths": ["README.md"] }),
        )
        .await;
}
