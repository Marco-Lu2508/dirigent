//! GIT23 acceptance tests: operation and conflict routes over HTTP (merge, rebase, abort, continue, the conflict model,
//! resolve and side). Test 3 is the ENG-04 acceptance test: the server resolution equals a CLI twin's tree.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[allow(dead_code)] // the helper's `revision_of` is for GIT18 tests
mod git_support;
mod support;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use dirigent_diff::compose::compose;
use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::GitEvent;
use dirigent_types::GlobalEvent;
use dirigent_types::merge::{ChunkChoice, ChunkKind, ConflictKind, ConflictModel};
use git_support::GitTestServer;
use serde_json::{Value, json};
use support::TestOptions;
use support::ws::Events;

/// The project reference every test sends.
fn repo_ref(server: &GitTestServer) -> Value {
    json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null })
}

/// A fixture with a local committer identity, as a user repository has. The server's git environment has no global
/// identity, so merges and continues need the repository's own configuration.
fn with_identity(fx: FixtureRepo) -> FixtureRepo {
    let _ = fx.git(&["config", "user.name", "Dirigent Test"]);
    let _ = fx.git(&["config", "user.email", "test@example.invalid"]);
    fx
}

/// A server whose project is the ENG-04 fixture: `f.txt` both modified, `g.txt` deleted by them, `h.txt` clean.
async fn conflicted() -> GitTestServer {
    GitTestServer::start_with_fixture(with_identity(FixtureRepo::conflicted_merge())).await
}

/// Fetches the conflict model of `path` and asserts the call succeeded.
async fn model_of(server: &GitTestServer, path: &str) -> ConflictModel {
    let (status, body) =
        server.post(routes::GIT_CONFLICT_MODEL, &json!({ "repo": repo_ref(server), "path": path })).await;
    assert_eq!(status, 200, "conflict model of {path}: {body}");
    serde_json::from_value(body).expect("a ConflictModel")
}

/// The text of the model with "ours then theirs" for every conflict chunk and the automatic result elsewhere.
fn ours_then_theirs(model: &ConflictModel) -> String {
    let merge = model.model.as_ref().expect("a text model");
    let choices: Vec<ChunkChoice> =
        merge
            .chunks
            .iter()
            .map(|chunk| {
                if chunk.kind == ChunkKind::Conflict {
                    ChunkChoice::OursThenTheirs
                } else {
                    ChunkChoice::Auto
                }
            })
            .collect();
    compose(merge, &choices).text
}

/// POSTs the resolution of `path` with `token` and `text` and returns the status and body.
async fn resolve_file(server: &GitTestServer, path: &str, token: &str, text: &str) -> (u16, Value) {
    let body = json!({ "repo": repo_ref(server), "path": path, "token": token, "text": text });
    server.post(routes::GIT_CONFLICT_RESOLVE, &body).await
}

/// Runs `git` in `fx` with `input` on stdin and returns the trimmed stdout; a failing command panics.
fn pipe(fx: &FixtureRepo, args: &[&str], input: &[u8]) -> String {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(fx.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git");
    child.stdin.take().expect("stdin").write_all(input).expect("write stdin");
    let out = child.wait_with_output().expect("git output");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Waits (up to five seconds) for a `GlobalEvent::Git` frame that satisfies `pred`.
async fn wait_git(events: &mut Events, pred: impl Fn(&GitEvent) -> bool) -> GitEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let frame =
            tokio::time::timeout_at(deadline, events.next()).await.expect("a matching git event within 5 s");
        if frame["type"] == "global"
            && let Ok(GlobalEvent::Git(event)) = serde_json::from_value::<GlobalEvent>(frame["event"].clone())
            && pred(&event)
        {
            return event;
        }
    }
}

/// `git status --porcelain` of the repository, empty when clean.
fn porcelain(fx: &FixtureRepo) -> String {
    fx.git(&["status", "--porcelain"])
}

/// Whether a merge is in progress on disk (`MERGE_HEAD` present).
fn merge_in_progress(fx: &FixtureRepo) -> bool {
    Path::new(&fx.root().join(".git").join("MERGE_HEAD")).exists()
}

/// Test 1: `git/conflicts` lists both conflicted files with their kinds and the operation in progress.
#[tokio::test]
async fn conflicts_list_files_kinds_and_operation() {
    let server = conflicted().await;
    let (status, body) = server.post(routes::GIT_CONFLICTS, &json!({ "repo": repo_ref(&server) })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["operation"], "merge");
    let files = body["files"].as_array().expect("files");
    let kind_of = |path: &str| files.iter().find(|f| f["path"] == path).map(|f| f["kind"].clone());
    assert_eq!(kind_of("f.txt"), Some(json!("both_modified")));
    assert_eq!(kind_of("g.txt"), Some(json!("deleted_by_them")));
    assert_eq!(files.len(), 2, "h.txt merged cleanly and is not listed: {body}");
    assert!(merge_in_progress(&server.fixture), "MERGE_HEAD is on disk");
}

/// Test 2: the model of `f.txt` composes with "ours then theirs" to the expected text, and its token is stable.
#[tokio::test]
async fn conflict_model_composes_and_token_is_stable() {
    let server = conflicted().await;
    let first = model_of(&server, "f.txt").await;
    let second = model_of(&server, "f.txt").await;
    assert_eq!(first.token, second.token, "the token does not change between calls");
    assert_eq!(first.kind, ConflictKind::BothModified);
    assert_eq!(ours_then_theirs(&first), "line1\nmain2\nother2\nline3\nline4\nline5\n");
}

/// Test 3 (ENG-04 acceptance): resolve `f.txt`, take the deletion of `g.txt`, continue. The result is a two-parent
/// merge commit whose tree equals a CLI twin resolved with the same texts, and the work tree is clean.
#[tokio::test]
async fn merge_workflow_over_http_equals_cli_twin() {
    let server = conflicted().await;
    let twin = server.fixture.twin();
    let model = model_of(&server, "f.txt").await;
    let text = ours_then_theirs(&model);

    let (status, body) = resolve_file(&server, "f.txt", &model.token, &text).await;
    assert_eq!(status, 200, "resolve f.txt: {body}");
    let (status, body) = server
        .post(
            routes::GIT_CONFLICT_SIDE,
            &json!({ "repo": repo_ref(&server), "path": "g.txt", "side": "delete" }),
        )
        .await;
    assert_eq!(status, 200, "delete g.txt: {body}");
    let (status, body) =
        server.post(routes::GIT_CONTINUE, &json!({ "repo": repo_ref(&server), "operation": "merge" })).await;
    assert_eq!(status, 200, "continue: {body}");
    assert_eq!(body["completed"], true, "continue completes: {body}");

    // The CLI twin, resolved with the same texts.
    twin.write_bytes("f.txt", text.as_bytes());
    let _ = twin.git(&["rm", "-q", "g.txt"]);
    let _ = twin.git(&["add", "f.txt"]);
    let _ = twin.git(&["commit", "-q", "--no-edit"]);

    let parents = server.fixture.git(&["rev-list", "--parents", "-n1", "HEAD"]);
    assert_eq!(parents.split_whitespace().count(), 3, "merge commit has two parents: {parents}");
    assert_eq!(porcelain(&server.fixture), "", "work tree and index are clean");
    assert!(!merge_in_progress(&server.fixture));
    assert_eq!(
        server.fixture.git(&["rev-parse", "HEAD^{tree}"]),
        twin.git(&["rev-parse", "HEAD^{tree}"]),
        "the tree equals the CLI twin"
    );
}

/// Test 4: `continue` with an unresolved path is 409 and changes nothing; `abort` restores the pre-merge state and
/// publishes a `GlobalEvent::Git` with `operation: true`.
#[tokio::test]
async fn continue_refused_while_unresolved_and_abort_restores_state() {
    let server = conflicted().await;
    let head_before = server.fixture.git(&["rev-parse", "HEAD"]);
    let status_before = porcelain(&server.fixture);
    let (status, body) =
        server.post(routes::GIT_CONTINUE, &json!({ "repo": repo_ref(&server), "operation": "merge" })).await;
    assert_eq!(status, 409, "unresolved continue: {body}");
    assert_eq!(porcelain(&server.fixture), status_before, "nothing changed");
    assert!(merge_in_progress(&server.fixture));

    let mut events = server.events().await;
    let (status, body) =
        server.post(routes::GIT_ABORT, &json!({ "repo": repo_ref(&server), "operation": "merge" })).await;
    assert_eq!(status, 200, "abort: {body}");
    assert!(body["status"]["operation"].is_null(), "no operation after abort: {body}");
    assert!(!merge_in_progress(&server.fixture), "MERGE_HEAD removed");
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head_before, "HEAD is the pre-merge commit");
    assert_eq!(porcelain(&server.fixture), "", "work tree restored");
    let event = wait_git(&mut events, |e| matches!(e, GitEvent::Changed { operation: true, .. })).await;
    assert!(matches!(event, GitEvent::Changed { operation: true, .. }));
}

/// Test 5: a rebase stops on a conflict (`completed: false`), the conflict is resolved and `continue` completes it.
#[tokio::test]
async fn rebase_stops_on_conflict_then_continues_to_completion() {
    let fx = with_identity(FixtureRepo::new());
    fx.write_bytes("f.txt", b"one\ntwo\nthree\n");
    let _ = fx.git(&["add", "f.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "feature"]);
    fx.write_bytes("f.txt", b"one\nfeature\nthree\n");
    let _ = fx.git(&["commit", "-q", "-am", "feature"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("f.txt", b"one\nupstream\nthree\n");
    let _ = fx.git(&["commit", "-q", "-am", "upstream"]);
    let _ = fx.git(&["checkout", "-q", "feature"]);
    let server = GitTestServer::start_with_fixture(fx).await;

    let (status, body) =
        server.post(routes::GIT_REBASE, &json!({ "repo": repo_ref(&server), "onto": "main" })).await;
    assert_eq!(status, 200, "rebase request: {body}");
    assert_eq!(body["completed"], false, "rebase stops: {body}");
    assert_eq!(body["conflicts"][0]["path"], "f.txt", "{body}");
    assert_eq!(body["status"]["operation"], "rebase");

    // During a rebase "ours" is the branch being rebased onto (main); take it, then continue.
    let (status, body) = server
        .post(
            routes::GIT_CONFLICT_SIDE,
            &json!({ "repo": repo_ref(&server), "path": "f.txt", "side": "ours" }),
        )
        .await;
    assert_eq!(status, 200, "take ours: {body}");
    let (status, body) =
        server.post(routes::GIT_CONTINUE, &json!({ "repo": repo_ref(&server), "operation": "rebase" })).await;
    assert_eq!(status, 200, "continue rebase: {body}");
    assert_eq!(body["completed"], true, "{body}");
    assert_eq!(porcelain(&server.fixture), "", "clean after rebase");
    assert_eq!(
        server.fixture.git(&["show", "HEAD:f.txt"]),
        "one\nupstream\nthree\n",
        "the rebased tip carries main's line"
    );
}

/// Test 6: a stale token is 409 and the file bytes are unchanged; NUL text is 400; a symlink at the target is 400.
#[tokio::test]
async fn stale_token_nul_text_and_symlink_target_are_refused() {
    let server = conflicted().await;
    let model = model_of(&server, "f.txt").await;

    // The CLI replaces the ours stage of f.txt (index-info), so the token of the model is stale.
    let blob = pipe(&server.fixture, &["hash-object", "-w", "--stdin"], b"changed by cli\n");
    let info = format!("100644 {blob} 2\tf.txt\n");
    pipe(&server.fixture, &["update-index", "--index-info"], info.as_bytes());
    let before = std::fs::read(server.fixture.root().join("f.txt")).expect("f.txt bytes");
    let (status, body) = resolve_file(&server, "f.txt", &model.token, "anything\n").await;
    assert_eq!(status, 409, "stale token: {body}");
    assert_eq!(
        std::fs::read(server.fixture.root().join("f.txt")).expect("f.txt bytes"),
        before,
        "file unchanged"
    );

    let fresh = model_of(&server, "f.txt").await;
    let (status, body) = resolve_file(&server, "f.txt", &fresh.token, "a\0b\n").await;
    assert_eq!(status, 400, "NUL text: {body}");
    assert_eq!(
        std::fs::read(server.fixture.root().join("f.txt")).expect("f.txt bytes"),
        before,
        "file unchanged"
    );

    // Symlink at the target: the file is replaced by a link to a file outside the repository.
    let outside = tempfile::tempdir().expect("outside dir");
    let target = outside.path().join("victim.txt");
    std::fs::write(&target, b"outside\n").expect("victim");
    std::fs::remove_file(server.fixture.root().join("f.txt")).expect("remove f.txt");
    std::os::unix::fs::symlink(&target, server.fixture.root().join("f.txt")).expect("symlink");
    let (status, body) = resolve_file(&server, "f.txt", &fresh.token, "x\n").await;
    assert_eq!(status, 400, "symlink target: {body}");
    assert_eq!(std::fs::read(&target).expect("victim"), b"outside\n", "the outside file is untouched");
}

/// Test 7: invalid revisions (`--abort`, `a b`, 300 bytes) are 400 and leave the repository unchanged.
#[tokio::test]
async fn invalid_merge_revisions_are_refused_and_change_nothing() {
    let fx = with_identity(FixtureRepo::new());
    fx.write_bytes("a.txt", b"a\n");
    let _ = fx.git(&["add", "a.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "init"]);
    let server = GitTestServer::start_with_fixture(fx).await;
    let head = server.fixture.git(&["rev-parse", "HEAD"]);
    let long = "x".repeat(300);
    for rev in ["--abort", "a b", long.as_str()] {
        let (status, body) =
            server.post(routes::GIT_MERGE, &json!({ "repo": repo_ref(&server), "rev": rev })).await;
        assert_eq!(status, 400, "rev {:?} is refused: {body}", rev.chars().take(12).collect::<String>());
    }
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head, "HEAD unchanged");
    assert!(!merge_in_progress(&server.fixture), "no merge started");
}

/// Test 8: two concurrent merges of the same revision both finish with 200 and the repository stays consistent. The
/// write lock serialises them; without it git's `index.lock` makes one of them fail.
#[tokio::test]
async fn concurrent_merges_both_finish_and_fsck_is_clean() {
    let fx = with_identity(FixtureRepo::new());
    fx.write_bytes("a.txt", b"a\n");
    let _ = fx.git(&["add", "a.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "feature"]);
    fx.write_bytes("b.txt", b"b\n");
    let _ = fx.git(&["add", "b.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "feature"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("c.txt", b"c\n");
    let _ = fx.git(&["add", "c.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "main"]);
    let server = GitTestServer::start_with_fixture(fx).await;
    let body = json!({ "repo": repo_ref(&server), "rev": "feature" });
    let (first, second) =
        tokio::join!(server.post(routes::GIT_MERGE, &body), server.post(routes::GIT_MERGE, &body));
    assert_eq!(first.0, 200, "first merge: {}", first.1);
    assert_eq!(second.0, 200, "second merge: {}", second.1);
    let fsck = Command::new("git")
        .args(["fsck", "--no-progress"])
        .current_dir(server.fixture.root())
        .output()
        .expect("fsck");
    assert!(fsck.status.success(), "fsck: {}", String::from_utf8_lossy(&fsck.stderr));
}

/// Test 8 (deterministic form): a merge waits for the root's write lock. The test holds the lock, starts the merge,
/// checks that it is still pending and HEAD did not move after 1 s, then releases the lock and checks that it completes.
/// The two-call race above passes by luck without the lock (the second merge is a no-op), so it cannot prove the lock.
#[tokio::test]
async fn merge_waits_for_the_root_write_lock() {
    let fx = with_identity(FixtureRepo::new());
    fx.write_bytes("a.txt", b"a\n");
    let _ = fx.git(&["add", "a.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "feature"]);
    fx.write_bytes("b.txt", b"b\n");
    let _ = fx.git(&["add", "b.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "feature"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("c.txt", b"c\n");
    let _ = fx.git(&["add", "c.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "main"]);
    let server = GitTestServer::start_with_fixture(fx).await;
    let root = std::fs::canonicalize(server.fixture.root()).unwrap();
    let head_before = server.fixture.git(&["rev-parse", "HEAD"]);
    let body = json!({ "repo": repo_ref(&server), "rev": "feature" });

    let guard = server.server.app.git.lock(&root).await;
    let mut merge = Box::pin(server.post(routes::GIT_MERGE, &body));
    tokio::select! {
        _ = &mut merge => panic!("merge finished while the write lock was held"),
        () = tokio::time::sleep(Duration::from_secs(1)) => {}
    }
    assert_eq!(server.fixture.git(&["rev-parse", "HEAD"]), head_before, "no merge while the lock is held");

    drop(guard);
    let (status, reply) = merge.await;
    assert_eq!(status, 200, "merge after release: {reply}");
    assert_ne!(
        server.fixture.git(&["rev-parse", "HEAD"]),
        head_before,
        "the merge ran once the lock was free"
    );
}

/// Test 9: a merge in a repository without a local identity uses `Settings.git.author`, and the merge commit carries
/// it. Without the author the route is refused with the Settings message and nothing changes.
#[tokio::test]
async fn merge_without_repo_identity_uses_settings_author() {
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"a\n");
    let _ = fx.git(&["add", "a.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "feature"]);
    fx.write_bytes("b.txt", b"b\n");
    let _ = fx.git(&["add", "b.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "feature"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("c.txt", b"c\n");
    let _ = fx.git(&["add", "c.txt"]);
    let _ = fx.git(&["commit", "-q", "-m", "main"]);
    let root = std::fs::canonicalize(fx.root()).expect("canonical fixture").display().to_string();
    let options = TestOptions {
        settings: Some(json!({
            "general": { "project_roots": [root] },
            "git": { "author": { "name": "Settings Author", "email": "settings@example.invalid" } }
        })),
        ..TestOptions::default()
    };
    let server = GitTestServer::start_with_options(options, fx).await;
    let head = server.fixture.git(&["rev-parse", "HEAD"]);
    let (status, body) =
        server.post(routes::GIT_MERGE, &json!({ "repo": repo_ref(&server), "rev": "feature" })).await;
    assert_eq!(status, 200, "merge with the settings author: {body}");
    assert_eq!(body["completed"], true, "{body}");
    assert_eq!(
        server.fixture.git(&["log", "-1", "--format=%an%ae"]),
        "Settings Authorsettings@example.invalid\n"
    );
    assert!(!merge_in_progress(&server.fixture));
    assert_eq!(porcelain(&server.fixture), "");
    assert_ne!(server.fixture.git(&["rev-parse", "HEAD"]), head);
}
