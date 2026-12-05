//! GIT21 acceptance tests: branch and stash routes (list, create, checkout with stash-first, delete preview and
//! confirm, the stash routes with their confirm previews, events and the audit lines).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

// This binary uses only part of the shared git test helper, so its other items are allowed to be unused here.
#[allow(dead_code)]
mod git_support;
mod support;

use std::sync::{Mutex as StdMutex, Once, OnceLock};
use std::time::Duration;

use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::{GitEvent, GlobalEvent};
use git_support::GitTestServer;
use serde_json::{Value, json};
use support::ws::Events;
use tracing_subscriber::fmt::MakeWriter;

/// Every audit line the process writes, as JSON lines. Installed once; the tests filter by their own repository name.
static AUDIT: OnceLock<StdMutex<Vec<u8>>> = OnceLock::new();
static INSTALL: Once = Once::new();

/// Writer that appends to the shared audit buffer.
struct Buffer;

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        AUDIT.get_or_init(|| StdMutex::new(Vec::new())).lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Makes [`Buffer`] the writer of the subscriber.
struct Maker;

impl<'a> MakeWriter<'a> for Maker {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Buffer {
        Buffer
    }
}

/// Installs the JSON subscriber that captures the audit target. A second install in the same process is ignored.
fn capture_audit() {
    INSTALL.call_once(|| {
        let subscriber =
            tracing_subscriber::fmt().json().with_writer(Maker).with_max_level(tracing::Level::INFO).finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

/// The audit entries (`op`, `detail`) written for the repository whose folder is called `repo`.
fn audit_for(repo: &str) -> Vec<(String, String)> {
    let raw = AUDIT.get_or_init(|| StdMutex::new(Vec::new())).lock().unwrap().clone();
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(&raw).lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
        let fields = &entry["fields"];
        if entry["target"] == "audit" && fields["repo"] == repo {
            out.push((
                fields["op"].as_str().unwrap_or_default().to_owned(),
                fields["detail"].as_str().unwrap_or_default().to_owned(),
            ));
        }
    }
    out
}

fn project_ref(id: &str) -> Value {
    json!({ "type": "project", "project_id": id, "worktree": null })
}

/// The folder name of the server's fixture repository: the key the audit lines carry.
fn repo_name(server: &GitTestServer) -> String {
    server.fixture.root().file_name().unwrap().to_string_lossy().into_owned()
}

/// Commits `body` to `rel` with message `msg`.
fn commit_file(fixture: &FixtureRepo, rel: &str, body: &str, msg: &str) {
    fixture.write_bytes(rel, body.as_bytes());
    let _ = fixture.git(&["add", rel]);
    let _ = fixture.git(&["commit", "-q", "-m", msg]);
}

/// Waits for the next `GlobalEvent::Git` frame on `events`; the deadline is the only bound, no fixed sleep.
async fn next_git(events: &mut Events) -> GitEvent {
    let frame = events
        .wait_for(
            "a git event",
            |f| {
                f["type"] == "global"
                    && serde_json::from_value::<GlobalEvent>(f["event"].clone())
                        .is_ok_and(|e| matches!(e, GlobalEvent::Git(_)))
            },
            Duration::from_secs(5),
        )
        .await;
    match serde_json::from_value::<GlobalEvent>(frame["event"].clone()).unwrap() {
        GlobalEvent::Git(event) => event,
        other => panic!("not a git event: {other:?}"),
    }
}

/// Test 1: the branch list names, current branch and remote branches equal what git reports.
#[tokio::test]
async fn branches_equal_git_branch_listing() {
    capture_audit();
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "a.txt", "a\n", "init");
    fixture.with_remote_branch("x");
    let _ = fixture.git(&["branch", "side"]);
    let server = GitTestServer::start_with_fixture(fixture).await;

    let (status, body) =
        server.post(routes::GIT_BRANCHES, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200, "branches: {body}");

    let mut expected: Vec<String> = server
        .fixture
        .git(&["for-each-ref", "--format=%(refname:short)", "refs/heads"])
        .lines()
        .map(str::to_owned)
        .collect();
    expected.sort();
    let mut listed: Vec<String> =
        body["local"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_owned()).collect();
    listed.sort();
    assert_eq!(listed, expected, "local names equal git's");
    assert_eq!(body["current"], "main", "current branch equals git's");
    let remote: Vec<&str> =
        body["remote"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert!(remote.contains(&"origin/x"), "remote-tracking branch is listed: {remote:?}");
}

/// Test 2: create with checkout switches; checkout back returns; a remote branch gets a tracking branch; a branch held
/// by another worktree is reported with its path and HEAD does not move.
#[tokio::test]
async fn create_checkout_tracking_and_worktree_hold() {
    capture_audit();
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "a.txt", "a\n", "init");
    // `--track` needs a configured remote named origin; the remote-tracking ref alone is not enough for git.
    let origin = fixture.root().display().to_string();
    let _ = fixture.git(&["remote", "add", "origin", origin.as_str()]);
    fixture.with_remote_branch("x");
    let wt = fixture.linked_worktree("held");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let project = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });

    let (status, body) = server
        .post(routes::GIT_BRANCH_CREATE, &json!({ "repo": project, "name": "feat", "checkout": true }))
        .await;
    assert_eq!(status, 200, "create with checkout: {body}");
    assert_eq!(server.fixture.git(&["branch", "--show-current"]).trim(), "feat");

    let (status, body) =
        server.post(routes::GIT_CHECKOUT, &json!({ "repo": project, "target": "main" })).await;
    assert_eq!(status, 200, "checkout back: {body}");
    assert!(body["worktree_path"].is_null());
    assert_eq!(server.fixture.git(&["branch", "--show-current"]).trim(), "main");

    let (status, body) =
        server.post(routes::GIT_CHECKOUT, &json!({ "repo": project, "target": "origin/x" })).await;
    assert_eq!(status, 200, "checkout of origin/x: {body}");
    assert_eq!(server.fixture.git(&["branch", "--show-current"]).trim(), "x");

    let head_before = server.fixture.git(&["rev-parse", "HEAD"]);
    let (status, body) =
        server.post(routes::GIT_CHECKOUT, &json!({ "repo": project, "target": "held" })).await;
    assert_eq!(status, 200, "checkout of a branch held by a worktree: {body}");
    let reported = body["worktree_path"].as_str().expect("worktree_path is set");
    assert_eq!(std::fs::canonicalize(reported).unwrap(), std::fs::canonicalize(&wt).unwrap());
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head_before, "HEAD is unchanged");
    assert_eq!(server.fixture.git(&["branch", "--show-current"]).trim(), "x", "no switch happened");
}

/// Test 3: with `stash_first` a dirty file that would block the switch is stashed under the documented message and the
/// switch happens; when the switch fails for another reason the stash is popped back and the work tree is as before.
#[tokio::test]
async fn stash_first_switches_and_pops_back_on_failure() {
    capture_audit();
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "f.txt", "a\n", "init");
    let _ = fixture.git(&["branch", "other"]);
    let _ = fixture.git(&["checkout", "-q", "other"]);
    commit_file(&fixture, "f.txt", "other\n", "other");
    let _ = fixture.git(&["checkout", "-q", "main"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let project = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });

    server.fixture.write_bytes("f.txt", b"dirty\n");
    let (status, body) = server
        .post(routes::GIT_CHECKOUT, &json!({ "repo": project, "target": "other", "stash_first": true }))
        .await;
    assert_eq!(status, 200, "stash-first switch: {body}");
    assert_eq!(server.fixture.git(&["branch", "--show-current"]).trim(), "other");
    let stashes = server.fixture.git(&["stash", "list"]);
    assert!(stashes.contains("dirigent: before switch to other"), "stash entry is named: {stashes}");

    // Back on main with the file dirty again; the target does not exist, so the switch fails and the stash returns.
    let _ = server.fixture.git(&["checkout", "-q", "main"]);
    server.fixture.write_bytes("f.txt", b"dirty again\n");
    let before = server.fixture.git(&["status", "--porcelain"]);
    let stash_count = server.fixture.git(&["stash", "list"]).lines().count();
    let (status, body) = server
        .post(
            routes::GIT_CHECKOUT,
            &json!({ "repo": project, "target": "no-such-branch", "stash_first": true }),
        )
        .await;
    assert_ne!(status, 200, "a failed switch is an error: {body}");
    assert_eq!(server.fixture.git(&["status", "--porcelain"]), before, "work tree is as before");
    assert_eq!(
        server.fixture.git(&["stash", "list"]).lines().count(),
        stash_count,
        "the stash was popped back"
    );
    assert_eq!(std::fs::read_to_string(server.fixture.root().join("f.txt")).unwrap(), "dirty again\n");
}

/// Test 4: the delete preview lists the commits only `doomed` holds and keeps the branch; a confirmed delete without
/// `force` is refused as unmerged; with `force` it deletes; the current branch is refused with 400; the delete is audited.
#[tokio::test]
async fn delete_previews_then_deletes_and_refuses_current_branch() {
    capture_audit();
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "a.txt", "a\n", "init");
    let _ = fixture.git(&["checkout", "-q", "-b", "doomed"]);
    commit_file(&fixture, "b.txt", "b\n", "only on doomed");
    let _ = fixture.git(&["checkout", "-q", "main"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let project = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });
    let repo = repo_name(&server);

    let (status, body) =
        server.post(routes::GIT_BRANCH_DELETE, &json!({ "repo": project, "name": "doomed" })).await;
    assert_eq!(status, 200, "preview: {body}");
    assert_eq!(body["performed"], false, "a preview performs nothing");
    let previewed: Vec<String> = body["unmerged_commits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["oid"].as_str().unwrap().to_owned())
        .collect();
    let expected: Vec<String> =
        server.fixture.git(&["rev-list", "doomed", "--not", "main"]).lines().map(str::to_owned).collect();
    assert_eq!(previewed, expected, "the preview lists the commits only doomed holds");
    assert!(
        !server.fixture.git(&["branch", "--list", "doomed"]).trim().is_empty(),
        "the branch survives the preview"
    );

    let (status, body) = server
        .post(routes::GIT_BRANCH_DELETE, &json!({ "repo": project, "name": "doomed", "confirm": true }))
        .await;
    assert_eq!(status, 409, "unmerged delete without force is refused: {body}");
    assert!(
        !server.fixture.git(&["branch", "--list", "doomed"]).trim().is_empty(),
        "still there after the refusal"
    );

    let (status, body) = server
        .post(
            routes::GIT_BRANCH_DELETE,
            &json!({ "repo": project, "name": "main", "force": true, "confirm": true }),
        )
        .await;
    assert_eq!(status, 400, "the current branch is refused: {body}");

    let (status, body) = server
        .post(
            routes::GIT_BRANCH_DELETE,
            &json!({ "repo": project, "name": "doomed", "force": true, "confirm": true }),
        )
        .await;
    assert_eq!(status, 200, "forced delete: {body}");
    assert_eq!(body["performed"], true);
    assert!(server.fixture.git(&["branch", "--list", "doomed"]).trim().is_empty(), "the branch is gone");

    let audit = audit_for(&repo);
    assert!(
        audit.iter().any(|(op, detail)| op == "git.branch.delete" && detail == "force=true"),
        "audit: {audit:?}"
    );
}

/// Test 5: stash push takes an untracked file; the list equals `git stash list`; apply keeps the entry; pop into a
/// conflict returns `completed: false` with the conflicted file and keeps the entry; drop and clear list their entries
/// without `confirm` and remove them with it.
#[tokio::test]
async fn stash_push_list_apply_pop_conflict_drop_clear() {
    capture_audit();
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "f.txt", "one\n", "init");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let project = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });
    let repo = repo_name(&server);

    server.fixture.write_bytes("f.txt", b"two\n");
    server.fixture.write_bytes("new.txt", b"untracked\n");
    let (status, body) = server
        .post(
            routes::GIT_STASH_PUSH,
            &json!({ "repo": project, "message": "wip", "include_untracked": true }),
        )
        .await;
    assert_eq!(status, 200, "push: {body}");
    assert!(!server.fixture.root().join("new.txt").exists(), "the untracked file was stashed");

    let (status, body) = server.post(routes::GIT_STASH_LIST, &json!({ "repo": project })).await;
    assert_eq!(status, 200, "list: {body}");
    assert_eq!(
        body["entries"].as_array().unwrap().len(),
        server.fixture.git(&["stash", "list"]).lines().count()
    );

    // Apply keeps the entry and restores both files.
    let (status, body) = server.post(routes::GIT_STASH_APPLY, &json!({ "repo": project, "index": 0 })).await;
    assert_eq!(status, 200, "apply: {body}");
    assert_eq!(body["completed"], true);
    assert_eq!(std::fs::read_to_string(server.fixture.root().join("f.txt")).unwrap(), "two\n");
    assert_eq!(server.fixture.git(&["stash", "list"]).lines().count(), 1, "apply keeps the entry");

    // Reset the work tree, then commit a competing change so popping the stash conflicts.
    let _ = server.fixture.git(&["reset", "-q", "--hard"]);
    let _ = std::fs::remove_file(server.fixture.root().join("new.txt"));
    commit_file(&server.fixture, "f.txt", "three\n", "competing");
    let (status, body) = server.post(routes::GIT_STASH_POP, &json!({ "repo": project, "index": 0 })).await;
    assert_eq!(status, 200, "pop with conflict: {body}");
    assert_eq!(body["completed"], false, "the pop stopped on a conflict");
    let conflicts: Vec<&str> =
        body["conflicts"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap()).collect();
    assert_eq!(conflicts, vec!["f.txt"], "the conflicted file is reported");
    assert_eq!(
        server.fixture.git(&["stash", "list"]).lines().count(),
        1,
        "a conflicting pop keeps the entry"
    );

    // Drop: a preview lists the entry and drops nothing; confirmed, it goes.
    let _ = server.fixture.git(&["reset", "-q", "--hard"]);
    let (status, body) = server.post(routes::GIT_STASH_DROP, &json!({ "repo": project, "index": 0 })).await;
    assert_eq!(status, 200, "drop preview: {body}");
    assert_eq!(body["performed"], false);
    assert_eq!(body["entries"].as_array().unwrap().len(), 1, "the preview lists what would go");
    assert_eq!(server.fixture.git(&["stash", "list"]).lines().count(), 1, "the preview dropped nothing");
    let (status, body) =
        server.post(routes::GIT_STASH_DROP, &json!({ "repo": project, "index": 0, "confirm": true })).await;
    assert_eq!(status, 200, "drop: {body}");
    assert_eq!(body["performed"], true);
    assert!(server.fixture.git(&["stash", "list"]).trim().is_empty(), "the entry is dropped");

    // Clear: a preview lists every entry and removes nothing; confirmed, all go.
    server.fixture.write_bytes("f.txt", b"four\n");
    let (status, body) = server.post(routes::GIT_STASH_PUSH, &json!({ "repo": project })).await;
    assert_eq!(status, 200, "second push: {body}");
    let (status, body) = server.post(routes::GIT_STASH_CLEAR, &json!({ "repo": project })).await;
    assert_eq!(status, 200, "clear preview: {body}");
    assert_eq!(body["performed"], false, "clear without confirm performs nothing");
    assert_eq!(body["entries"].as_array().unwrap().len(), 1, "the preview lists the entries");
    assert_eq!(server.fixture.git(&["stash", "list"]).lines().count(), 1, "the preview cleared nothing");
    let (status, body) =
        server.post(routes::GIT_STASH_CLEAR, &json!({ "repo": project, "confirm": true })).await;
    assert_eq!(status, 200, "clear: {body}");
    assert_eq!(body["performed"], true);
    assert!(server.fixture.git(&["stash", "list"]).trim().is_empty(), "every entry is cleared");

    let ops: Vec<String> = audit_for(&repo).into_iter().map(|(op, _)| op).collect();
    for op in ["git.stash.push", "git.stash.apply", "git.stash.pop", "git.stash.drop", "git.stash.clear"] {
        assert!(ops.iter().any(|o| o == op), "audit line {op} is written: {ops:?}");
    }
}

/// Test 6: every write publishes a `GlobalEvent::Git` change event; the event is opened before the write and the write's
/// own event is awaited under a deadline.
#[tokio::test]
async fn each_write_publishes_a_git_event() {
    capture_audit();
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "f.txt", "one\n", "init");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let project = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });

    let mut events = server.events().await;
    let (status, body) = server
        .post(routes::GIT_BRANCH_CREATE, &json!({ "repo": project, "name": "ev", "checkout": false }))
        .await;
    assert_eq!(status, 200, "create: {body}");
    assert!(
        matches!(next_git(&mut events).await, GitEvent::Changed { refs: true, .. }),
        "create publishes a refs change"
    );

    let mut events = server.events().await;
    server.fixture.write_bytes("f.txt", b"two\n");
    let (status, body) = server.post(routes::GIT_STASH_PUSH, &json!({ "repo": project })).await;
    assert_eq!(status, 200, "stash push: {body}");
    assert!(matches!(next_git(&mut events).await, GitEvent::Changed { .. }), "stash push publishes a change");

    let mut events = server.events().await;
    let (status, body) =
        server.post(routes::GIT_STASH_CLEAR, &json!({ "repo": project, "confirm": true })).await;
    assert_eq!(status, 200, "stash clear: {body}");
    assert!(
        matches!(next_git(&mut events).await, GitEvent::Changed { .. }),
        "stash clear publishes a change"
    );

    let mut events = server.events().await;
    let (status, body) = server
        .post(routes::GIT_BRANCH_DELETE, &json!({ "repo": project, "name": "ev", "confirm": true }))
        .await;
    assert_eq!(status, 200, "delete: {body}");
    assert!(
        matches!(next_git(&mut events).await, GitEvent::Changed { refs: true, .. }),
        "delete publishes a refs change"
    );
}

/// Write routes start with the trust gate: a repository whose configuration can run programs answers 409 naming the
/// key and writes nothing until its root is trusted; after trust the same write goes through.
#[tokio::test]
async fn write_routes_refuse_risky_config_until_trusted() {
    let fixture = FixtureRepo::new();
    commit_file(&fixture, "f.txt", "one\n", "init");
    let _ = fixture.git(&["config", "--local", "alias.zz", "!echo hi"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let project = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });
    let create = json!({ "repo": project, "name": "gated", "checkout": false });

    let (status, body) = server.post(routes::GIT_BRANCH_CREATE, &create).await;
    assert_eq!(status, 409, "risky config refuses the write before trust: {body}");
    assert!(body.to_string().contains("alias.zz"), "the refusal names the risky key: {body}");
    assert!(
        server.fixture.git(&["branch", "--list", "gated"]).trim().is_empty(),
        "the refused create wrote nothing"
    );

    let (status, body) = server.post(routes::GIT_TRUST, &json!({ "repo": project })).await;
    assert_eq!(status, 200, "trust: {body}");
    let (status, body) = server.post(routes::GIT_BRANCH_CREATE, &create).await;
    assert_eq!(status, 200, "create after trust: {body}");
    assert!(
        !server.fixture.git(&["branch", "--list", "gated"]).trim().is_empty(),
        "the create after trust landed"
    );
}
