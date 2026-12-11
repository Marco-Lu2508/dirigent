//! GIT22 acceptance tests: linked worktrees (list, add, open as a project, remove).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

// `git_support` is shared with the other git test binaries; this one uses only `GitTestServer`.
#[allow(dead_code)]
mod git_support;
mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::GlobalEvent;
use git_support::GitTestServer;
use serde_json::{Value, json};

/// A fixture with one commit, so branches and worktrees can be created from it.
fn committed_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    fixture
}

/// The repository reference of the server's fixture project.
fn repo(project: &str) -> Value {
    json!({ "type": "project", "project_id": project, "worktree": null })
}

/// Canonical text form of a path that exists.
fn canon(path: &Path) -> String {
    std::fs::canonicalize(path).expect("canonical path").display().to_string()
}

/// `git/worktrees` of the server's fixture project.
async fn list(server: &GitTestServer) -> Value {
    let (status, body) =
        server.post(routes::GIT_WORKTREES, &json!({ "repo": repo(server.project.as_str()) })).await;
    assert_eq!(status, 200, "listing worktrees: {body}");
    body
}

/// The entry of the listing whose path is `path` (canonical text).
fn entry<'a>(listing: &'a Value, path: &str) -> &'a Value {
    listing["worktrees"]
        .as_array()
        .expect("worktrees array")
        .iter()
        .find(|e| e["path"] == path)
        .unwrap_or_else(|| panic!("no entry for {path} in {listing}"))
}

/// `git/worktree/add` of `branch` at `path` (or the default folder when `None`).
async fn add(server: &GitTestServer, branch: &str, new_branch: bool, path: Option<&Path>) -> (u16, Value) {
    let path = path.map(|p| p.display().to_string());
    let body = json!({ "repo": repo(server.project.as_str()), "branch": branch, "new_branch": new_branch, "path": path });
    server.post(routes::GIT_WORKTREE_ADD, &body).await
}

/// Whether a `ProjectRemoved` event arrives on `events` within the wait.
async fn wait_project_removed(events: &mut support::ws::Events) -> Value {
    events
        .wait_for(
            "ProjectRemoved",
            |frame| {
                frame["type"] == "global"
                    && serde_json::from_value::<GlobalEvent>(frame["event"].clone())
                        .is_ok_and(|e| matches!(e, GlobalEvent::ProjectRemoved { .. }))
            },
            Duration::from_secs(10),
        )
        .await
}

/// Test 1: add with a new branch creates the directory and lists it; a path outside the roots is refused with
/// nothing created; an existing branch with `new_branch` is a conflict.
#[tokio::test]
async fn add_creates_under_data_dir_and_refuses_outside_and_existing_branch() {
    let server = GitTestServer::start_with_fixture(committed_fixture()).await;
    let data_wt = server.server.data_dir.join("worktrees");

    let (status, body) = add(&server, "feat-a", true, None).await;
    assert_eq!(status, 200, "add with a new branch: {body}");
    let path = PathBuf::from(body["path"].as_str().expect("path"));
    assert!(path.is_dir(), "the worktree directory exists");
    assert!(path.starts_with(canon(&data_wt).as_str()), "default folder lies under <data_dir>/worktrees");
    assert_eq!(body["branch"], "feat-a", "WorktreeInfo names the branch");
    assert_eq!(body["main"], false);
    assert!(server.fixture.git(&["worktree", "list", "--porcelain"]).contains(&canon(&path)));

    let outside = tempfile::tempdir().expect("outside dir");
    let target = outside.path().join("nope");
    let (status, body) = add(&server, "feat-o", true, Some(&target)).await;
    assert_eq!(status, 400, "a path outside the roots is refused: {body}");
    assert!(!target.exists(), "nothing is created outside the roots");

    let explicit = data_wt.join("again");
    let (status, body) = add(&server, "feat-a", true, Some(&explicit)).await;
    assert_eq!(status, 409, "an existing branch with new_branch is a conflict: {body}");
}

/// Test 2: open registers the worktree as a project (idempotently), a session on it runs in the worktree, and the
/// listing then shows the project id for the entry.
#[tokio::test]
async fn open_registers_once_and_session_runs_in_worktree() {
    let server = GitTestServer::start_with_fixture(committed_fixture()).await;
    let target = server.server.data_dir.join("worktrees").join("open-b");
    let (status, body) = add(&server, "feat-b", true, Some(&target)).await;
    assert_eq!(status, 200, "add: {body}");
    let wt = canon(&target);

    let open = json!({ "repo": repo(server.project.as_str()), "path": wt });
    let (status, first) = server.post(routes::GIT_WORKTREE_OPEN, &open).await;
    assert_eq!(status, 200, "open: {first}");
    assert_eq!(first["path"], wt, "the project path is the canonical worktree path");
    let id = first["id"].as_str().expect("project id").to_owned();

    let (status, second) = server.post(routes::GIT_WORKTREE_OPEN, &open).await;
    assert_eq!(status, 200, "second open: {second}");
    assert_eq!(second["id"], id, "a second open returns the same project");

    let (status, session) = server
        .post(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "project_id": id, "cwd": wt }))
        .await;
    assert_eq!(status, 200, "session on the worktree project: {session}");
    // `git/status` is served by GIT19 (routes_read), not on this branch yet: the session's cwd and the listed branch
    // stand in for "git/status reports the worktree's branch" until then.
    assert_eq!(session["cwd"], wt, "the session runs in the worktree");

    let listing = list(&server).await;
    assert_eq!(entry(&listing, &wt)["branch"], "feat-b", "the worktree is on its branch");
    assert_eq!(entry(&listing, &wt)["project_id"], id, "the listing shows the registered project");
}

/// Test 3: remove previews dirty files with `confirm:false` and removes nothing; `confirm:true` without force is a
/// conflict; with force the directory and its project go, the `ProjectRemoved` event arrives, and `removed_project`
/// is set.
#[tokio::test]
async fn remove_previews_refuses_dirty_then_force_removes_project_and_folder() {
    let server = GitTestServer::start_with_fixture(committed_fixture()).await;
    let target = server.server.data_dir.join("worktrees").join("dirty-c");
    let (status, body) = add(&server, "feat-c", true, Some(&target)).await;
    assert_eq!(status, 200, "add: {body}");
    let wt = canon(&target);
    let (status, opened) = server
        .post(routes::GIT_WORKTREE_OPEN, &json!({ "repo": repo(server.project.as_str()), "path": wt }))
        .await;
    assert_eq!(status, 200, "open: {opened}");
    let id = opened["id"].as_str().expect("project id").to_owned();
    std::fs::write(target.join("dirty.txt"), b"local\n").expect("dirty file");

    let mut events = server.events().await;
    let remove = |force: bool, confirm: bool| json!({ "repo": repo(server.project.as_str()), "path": wt, "force": force, "confirm": confirm });

    let (status, preview) = server.post(routes::GIT_WORKTREE_REMOVE, &remove(false, false)).await;
    assert_eq!(status, 200, "preview: {preview}");
    assert_eq!(preview["performed"], false);
    assert!(preview["dirty_files"].as_array().expect("dirty").iter().any(|f| f == "dirty.txt"));
    assert!(target.is_dir(), "a preview removes nothing");
    assert_eq!(entry(&list(&server).await, &wt)["project_id"], id, "a preview keeps the project registered");

    let (status, body) = server.post(routes::GIT_WORKTREE_REMOVE, &remove(false, true)).await;
    assert_eq!(status, 409, "a dirty tree without force is refused: {body}");
    assert!(target.is_dir(), "a refused removal keeps the folder");

    let (status, body) = server.post(routes::GIT_WORKTREE_REMOVE, &remove(true, true)).await;
    assert_eq!(status, 200, "forced removal: {body}");
    assert_eq!(body["performed"], true);
    assert_eq!(body["removed_project"], id, "the removed project is reported");
    assert!(!target.exists(), "the folder is gone");
    let frame = wait_project_removed(&mut events).await;
    assert_eq!(frame["event"]["data"]["id"], id, "ProjectRemoved names the project");
}

/// Test 4: the main worktree cannot be opened or removed; both answer 400 and the folder stays.
#[tokio::test]
async fn main_tree_cannot_be_opened_or_removed() {
    let server = GitTestServer::start_with_fixture(committed_fixture()).await;
    let main = canon(server.fixture.root());
    let (status, body) = server
        .post(routes::GIT_WORKTREE_OPEN, &json!({ "repo": repo(server.project.as_str()), "path": main }))
        .await;
    assert_eq!(status, 400, "opening the main tree: {body}");
    let remove =
        json!({ "repo": repo(server.project.as_str()), "path": main, "force": true, "confirm": true });
    let (status, body) = server.post(routes::GIT_WORKTREE_REMOVE, &remove).await;
    assert_eq!(status, 400, "removing the main tree: {body}");
    assert!(server.fixture.root().is_dir(), "the main tree is still there");
}

/// Test: worktree add goes through the trust gate like every other write — on a repository whose
/// configuration can run programs it is refused (409 naming the key) until trusted, because checking
/// files out would run smudge filters and the post-checkout hook.
#[tokio::test]
async fn add_refuses_risky_config_until_trusted() {
    let fixture = committed_fixture();
    let _ = fixture.git(&["config", "filter.x.smudge", "touch marker"]);
    let server = GitTestServer::start_with_fixture(fixture).await;

    let (status, body) = add(&server, "gated-wt", true, None).await;
    assert_eq!(status, 409, "the gated add is refused: {body}");
    assert!(body.to_string().contains("filter.x.smudge"), "the refusal names the key: {body}");

    let (status, body) =
        server.post(routes::GIT_TRUST, &json!({ "repo": repo(server.project.as_str()) })).await;
    assert_eq!(status, 200, "trust: {body}");
    let (status, body) = add(&server, "gated-wt", true, None).await;
    assert_eq!(status, 200, "the add after trust lands: {body}");
}

/// Test 5: a worktree folder name with spaces and unicode is added and opened.
#[tokio::test]
async fn folder_name_with_spaces_and_unicode_works() {
    let server = GitTestServer::start_with_fixture(committed_fixture()).await;
    let target = server.server.data_dir.join("worktrees").join("wt ünï 空格");
    let (status, body) = add(&server, "feat-u", true, Some(&target)).await;
    assert_eq!(status, 200, "add: {body}");
    let wt = canon(&target);
    let (status, opened) = server
        .post(routes::GIT_WORKTREE_OPEN, &json!({ "repo": repo(server.project.as_str()), "path": wt }))
        .await;
    assert_eq!(status, 200, "open: {opened}");
    assert_eq!(opened["path"], wt);
    assert_eq!(opened["name"], "wt ünï 空格", "the project is named after the folder");
}
