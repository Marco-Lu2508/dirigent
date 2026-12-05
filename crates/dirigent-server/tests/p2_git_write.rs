//! GIT20 acceptance tests: the write routes (init, stage, unstage, hunks, discard, commit, reset, ignore).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[allow(dead_code)] // this binary uses only the server and repository helpers of git_support
mod git_support;
mod support;

use std::time::Duration;

use dirigent_git::diff::DiffQuery;
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::DiffScope;
use git_support::{GitTestServer, collect_git};
use serde_json::{Value, json};
use support::TestOptions;

fn project_ref(id: &str) -> Value {
    json!({ "type": "project", "project_id": id, "worktree": null })
}

/// Starts a server like `GitTestServer::start_with_fixture`, with a commit author in the settings so commits do
/// not depend on the machine's git identity.
async fn start_with_author(fixture: FixtureRepo) -> GitTestServer {
    let root = std::fs::canonicalize(fixture.root()).unwrap().display().to_string();
    let settings = json!({
        "general": { "project_roots": [root] },
        "git": { "author": { "name": "Tester", "email": "tester@example.com" } },
    });
    let options = TestOptions { settings: Some(settings), ..TestOptions::default() };
    GitTestServer::start_with_options(options, fixture).await
}

/// A fixture with one committed file `a.txt` of thirty lines.
fn committed_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    let text = format_lines(30);
    fixture.write_bytes("a.txt", text.as_bytes());
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    fixture
}

/// Test 1: `stage` shows the staged entry; `unstage` returns to the start; both answer with the status.
#[tokio::test]
async fn stage_then_unstage_round_trips_and_answers_status() {
    let fixture = committed_fixture();
    fixture.write_bytes("a.txt", b"changed\n");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let (status, body) =
        server.post(routes::GIT_STAGE, &json!({ "repo": repo_ref, "paths": ["a.txt"] })).await;
    assert_eq!(status, 200, "stage: {body}");
    assert!(body["status"].is_object(), "status JSON in response: {body}");
    let staged = server.fixture.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(staged.trim(), "a.txt", "entry is staged");

    let (status, body) =
        server.post(routes::GIT_UNSTAGE, &json!({ "repo": repo_ref, "paths": ["a.txt"] })).await;
    assert_eq!(status, 200, "unstage: {body}");
    assert!(body["status"].is_object(), "status JSON in response: {body}");
    assert_eq!(server.fixture.git(&["diff", "--cached", "--name-only"]).trim(), "", "back to the start");
}

/// Test 2: `discard` preview changes nothing; confirmed discard restores the file; untracked files need the flag.
#[tokio::test]
async fn discard_previews_then_restores_and_audits() {
    let fixture = committed_fixture();
    fixture.write_bytes("a.txt", b"changed\n");
    fixture.write_bytes("new.txt", b"untracked\n");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let before = std::fs::read(server.fixture.root().join("a.txt")).unwrap();

    let (status, body) = server
        .post(
            routes::GIT_DISCARD,
            &json!({ "repo": repo_ref, "paths": ["a.txt", "new.txt"], "confirm": false }),
        )
        .await;
    assert_eq!(status, 200, "preview: {body}");
    assert_eq!(body["performed"], false);
    assert_eq!(body["files"], json!(["a.txt"]));
    assert!(body["status"].is_null());
    assert_eq!(
        std::fs::read(server.fixture.root().join("a.txt")).unwrap(),
        before,
        "preview changes nothing"
    );

    let (status, body) = server
        .post(
            routes::GIT_DISCARD,
            &json!({ "repo": repo_ref, "paths": ["a.txt", "new.txt"], "confirm": true, "include_untracked": true }),
        )
        .await;
    assert_eq!(status, 200, "discard: {body}");
    assert_eq!(body["performed"], true);
    assert_eq!(std::fs::read_to_string(server.fixture.root().join("a.txt")).unwrap(), format_lines(30));
    assert!(!server.fixture.root().join("new.txt").exists(), "untracked removed with the flag");
}

fn format_lines(n: u32) -> String {
    (1..=n).fold(String::new(), |mut out, i| {
        use std::fmt::Write as _;
        let _ = writeln!(out, "line {i}");
        out
    })
}

/// Test 3: a stale hunk token is 409 and leaves the index alone; a fresh token stages exactly the hunk.
#[tokio::test]
async fn hunk_token_guards_stage_and_stage_is_exact() {
    let fixture = committed_fixture();
    let mut text = format_lines(30);
    text = text.replace("line 2\n", "two\n").replace("line 28\n", "twenty eight\n");
    fixture.write_bytes("a.txt", text.as_bytes());
    let server = GitTestServer::start_with_fixture(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let repo = Repo::open(server.server.app.git.runner(), server.fixture.root()).await.unwrap();
    let query = DiffQuery { context: 3, ignore_whitespace: false };
    let file = repo.diff_file(&DiffScope::WorkTree, "a.txt", &query).await.unwrap();
    assert!(file.hunks.len() >= 2, "two separate hunks");

    // Stale: the file changes after the diff the user saw.
    server.fixture.write_bytes("a.txt", b"edited after the diff\n");
    let (status, body) = server
        .post(
            routes::GIT_STAGE_HUNKS,
            &json!({ "repo": repo_ref, "scope": {"type": "work_tree"}, "path": "a.txt", "token": file.token, "hunks": [file.hunks[0].id] }),
        )
        .await;
    assert_eq!(status, 409, "stale token: {body}");
    assert_eq!(server.fixture.git(&["diff", "--cached", "--name-only"]).trim(), "", "index unchanged");

    // Fresh: the file is back to the two-edit state, a new diff and token, one hunk.
    server.fixture.write_bytes("a.txt", text.as_bytes());
    let file = repo.diff_file(&DiffScope::WorkTree, "a.txt", &query).await.unwrap();
    let (status, body) = server
        .post(
            routes::GIT_STAGE_HUNKS,
            &json!({ "repo": repo_ref, "scope": {"type": "work_tree"}, "path": "a.txt", "token": file.token, "hunks": [file.hunks[0].id] }),
        )
        .await;
    assert_eq!(status, 200, "fresh token: {body}");
    assert_eq!(server.fixture.git(&["diff", "--cached", "--numstat"]).trim(), "1\t1\ta.txt");
}

/// Test 4 (part): an empty message is 400 and creates no commit; a real message commits and returns the files.
#[tokio::test]
async fn commit_creates_commit_and_refuses_empty_message() {
    let fixture = committed_fixture();
    fixture.write_bytes("a.txt", b"changed\n");
    let server = start_with_author(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let head_before = server.fixture.git(&["rev-parse", "HEAD"]);

    let (status, body) = server
        .post(routes::GIT_COMMIT, &json!({ "repo": repo_ref, "message": "", "paths": ["a.txt"] }))
        .await;
    assert_eq!(status, 400, "empty message: {body}");
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head_before, "no commit made");

    let (status, body) = server
        .post(routes::GIT_COMMIT, &json!({ "repo": repo_ref, "message": "change a", "paths": ["a.txt"] }))
        .await;
    assert_eq!(status, 200, "commit: {body}");
    assert_eq!(body["committed_files"], 1);
    assert_eq!(server.fixture.git(&["log", "-1", "--format=%s"]).trim(), "change a");
}

/// Test 5: `reset` hard without confirm previews and changes nothing; with confirm HEAD moves.
#[tokio::test]
async fn hard_reset_previews_without_confirm_and_moves_head_with_it() {
    let fixture = committed_fixture();
    fixture.write_bytes("a.txt", b"second\n");
    let _ = fixture.git(&["commit", "-qam", "second"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let head = server.fixture.git(&["rev-parse", "HEAD"]);

    let (status, body) = server
        .post(
            routes::GIT_RESET,
            &json!({ "repo": repo_ref, "rev": "HEAD~1", "mode": "hard", "confirm": false }),
        )
        .await;
    assert_eq!(status, 200, "preview: {body}");
    assert_eq!(body["performed"], false);
    assert!(body["lost_commits"].as_array().is_some_and(|c| !c.is_empty()), "lost commits listed: {body}");
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head, "preview moves nothing");

    let (status, body) = server
        .post(
            routes::GIT_RESET,
            &json!({ "repo": repo_ref, "rev": "HEAD~1", "mode": "hard", "confirm": true }),
        )
        .await;
    assert_eq!(status, 200, "reset: {body}");
    assert_ne!(server.fixture.git(&["rev-parse", "HEAD"]), head, "HEAD moved");
}

/// Test 6: `init` on a plain folder makes branch `main`; on a repository it is 409; a dash-led branch is 400.
#[tokio::test]
async fn init_creates_main_refuses_existing_and_bad_branch() {
    let fixture = FixtureRepo::new();
    let plain = fixture.root().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let server = GitTestServer::start_with_fixture(fixture).await;
    let (status, body) =
        server.post(routes::PROJECT_ADD, &json!({ "path": plain.display().to_string() })).await;
    assert_eq!(status, 200, "adding plain folder: {body}");
    let plain_ref = project_ref(body["id"].as_str().unwrap());

    let (status, body) = server.post(routes::GIT_INIT, &json!({ "repo": plain_ref.clone() })).await;
    assert_eq!(status, 200, "init: {body}");
    let branch = std::process::Command::new("git")
        .arg("-C")
        .arg(&plain)
        .args(["branch", "--show-current"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&branch.stdout).trim(), "main");

    let (status, _) = server.post(routes::GIT_INIT, &json!({ "repo": plain_ref.clone() })).await;
    assert_eq!(status, 409, "existing repository is refused");

    let (status, _) =
        server.post(routes::GIT_INIT, &json!({ "repo": plain_ref, "initial_branch": "-x" })).await;
    assert_eq!(status, 400, "dash-led branch is refused");
}

/// Test 4 (part): a commit publishes a `GlobalEvent::Git` change event.
#[tokio::test]
async fn commit_publishes_git_change_event() {
    let fixture = committed_fixture();
    fixture.write_bytes("a.txt", b"changed\n");
    let server = start_with_author(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let mut events = server.events().await;
    let (status, body) = server
        .post(routes::GIT_COMMIT, &json!({ "repo": repo_ref, "message": "event", "paths": ["a.txt"] }))
        .await;
    assert_eq!(status, 200, "commit: {body}");
    let got = collect_git(&mut events, Duration::from_secs(2)).await;
    assert!(!got.is_empty(), "a git change event follows the commit");
}

/// Test 4 (part): a refusing pre-commit hook gives 400 with its text. Spec GIT9: a path this call staged for the first
/// time (no index entry before) is unstaged again; a tracked path that already had an index entry stays staged.
#[tokio::test]
async fn refusing_hook_gives_400_and_follows_the_first_stage_rule() {
    let fixture = committed_fixture();
    fixture.write_bytes("new.txt", b"new file\n");
    fixture.write_bytes("a.txt", b"changed\n");
    // `a.txt` is tracked and already has an index entry before the call; `new.txt` has none.
    let _ = fixture.git(&["add", "a.txt"]);
    let hook = fixture.root().join(".git").join("hooks").join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'hook says no' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let server = start_with_author(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let (status, body) = server
        .post(
            routes::GIT_COMMIT,
            &json!({ "repo": repo_ref, "message": "refused", "paths": ["new.txt", "a.txt"] }),
        )
        .await;
    assert_eq!(status, 400, "hook refusal: {body}");
    assert!(body["message"].as_str().is_some_and(|m| m.contains("hook says no")), "hook text: {body}");
    assert_eq!(
        server.fixture.git(&["diff", "--cached", "--name-only"]).trim(),
        "a.txt",
        "new.txt (first staged by this call) is unstaged; a.txt (already indexed) stays staged"
    );
}

/// Test 7: a repository whose config can run programs is refused by `stage` until trusted; then the filter runs.
#[tokio::test]
async fn stage_refused_until_trusted_then_runs_the_filter() {
    let fixture = committed_fixture();
    let _ = fixture.git(&["config", "filter.x.clean", "touch filter-ran"]);
    fixture.write_bytes(".gitattributes", b"* filter=x\n");
    fixture.write_bytes("a.txt", b"changed\n");
    let server = start_with_author(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let marker = server.fixture.root().join("filter-ran");

    let (status, body) =
        server.post(routes::GIT_STAGE, &json!({ "repo": repo_ref, "paths": ["a.txt"] })).await;
    assert_eq!(status, 409, "untrusted stage is refused: {body}");
    assert!(!marker.exists(), "the filter did not run before trust");

    let (status, _) = server.post(routes::GIT_TRUST, &json!({ "repo": repo_ref })).await;
    assert_eq!(status, 200);
    let (status, body) =
        server.post(routes::GIT_STAGE, &json!({ "repo": repo_ref, "paths": ["a.txt"] })).await;
    assert_eq!(status, 200, "trusted stage: {body}");
    assert!(marker.exists(), "the filter ran on the trusted path");
}

/// Test 8: a commit waits for the root's write lock. The test holds the lock, starts the commit, checks that the
/// commit is still pending and HEAD did not move after 2 s, then releases the lock and checks that it completes.
/// The window is 2 s: a commit through the stack with the lock skipped finishes well inside it, and the check fails.
#[tokio::test]
async fn commit_waits_for_the_root_write_lock_and_fsck_is_clean() {
    let fixture = committed_fixture();
    fixture.write_bytes("a.txt", b"changed\n");
    let server = start_with_author(fixture).await;
    let repo_ref = project_ref(server.project.as_str());
    let root = std::fs::canonicalize(server.fixture.root()).unwrap();
    let head_before = server.fixture.git(&["rev-parse", "HEAD"]);
    let body = json!({ "repo": repo_ref, "message": "under lock", "paths": ["a.txt"] });

    let guard = server.server.app.git.lock(&root).await;
    let mut commit = Box::pin(server.post(routes::GIT_COMMIT, &body));
    tokio::select! {
        _ = &mut commit => panic!("commit finished while the write lock was held"),
        () = tokio::time::sleep(Duration::from_secs(2)) => {}
    }
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head_before, "no commit while the lock is held");

    drop(guard);
    let (status, reply) = commit.await;
    assert_eq!(status, 200, "commit after release: {reply}");
    assert_eq!(server.fixture.git(&["log", "-1", "--format=%s"]).trim(), "under lock");
    let fsck = std::process::Command::new("git")
        .arg("-C")
        .arg(server.fixture.root())
        .args(["fsck", "--no-dangling"])
        .status()
        .unwrap();
    assert!(fsck.success(), "git fsck is clean");
}
