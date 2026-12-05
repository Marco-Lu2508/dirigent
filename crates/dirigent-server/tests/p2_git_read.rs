#![allow(dead_code)] // git_support::revision_of is used by the GIT18 tests only
//! GIT19 acceptance tests: the read routes of the git service (status, diff files, diff file, blob, log, commit files).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod git_support;
mod support;

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use base64::Engine as _;
use dirigent_diff::patch::{PatchLimits, parse_patch};
use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use git_support::GitTestServer;
use serde_json::{Value, json};

/// Synthetic PNG bytes: the signature plus filler. Only the signature and the bytes matter to the blob route.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic-image-bytes";

/// (path, index letter, worktree letter); untracked entries are ("?", "?").
type Entries = BTreeSet<(String, String, String)>;
/// (path, additions, deletions) of a diff listing.
type Numstat = BTreeSet<(String, u64, u64)>;

fn repo_ref(server: &GitTestServer) -> Value {
    json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null })
}

/// POSTs to a read route and asserts 200.
async fn post_ok(server: &GitTestServer, route: &str, body: Value) -> Value {
    let (status, got) = server.post(route, &body).await;
    assert_eq!(status, 200, "{route} answers 200: {got}");
    got
}

/// Eight commits on `main`, then eight kinds of change, none of them committed.
fn fixture() -> FixtureRepo {
    let f = FixtureRepo::new();
    for i in 0..7 {
        f.write_bytes(&format!("c{i}.txt"), format!("commit {i}\n").as_bytes());
        let msg = format!("c{i}");
        let _ = f.git(&["add", "."]);
        let _ = f.git(&["commit", "-q", "-m", &msg]);
    }
    f.write_bytes("f.txt", b"line1\nline2\nline3\nline4\nline5\n");
    f.write_bytes("old.txt", b"old name\n");
    f.write_bytes("del.txt", b"to delete\n");
    f.write_bytes("gone.txt", b"staged delete\n");
    f.write_bytes("mm.txt", b"mm base\n");
    f.write_bytes("run.sh", b"#!/bin/sh\necho hi\n");
    f.write_bytes("image.png", PNG);
    let _ = f.git(&["add", "."]);
    let _ = f.git(&["commit", "-q", "-m", "files"]);
    // 1: modified in the work tree.
    f.write_bytes("f.txt", b"line1\nline2 changed\nline3\nline4\nline5\n");
    // 2: added and staged.
    f.write_bytes("new.txt", b"new\n");
    let _ = f.git(&["add", "new.txt"]);
    // 3: deleted in the work tree.
    std::fs::remove_file(f.root().join("del.txt")).unwrap();
    // 4: untracked.
    f.write_bytes("u.txt", b"untracked\n");
    // 5: renamed and staged.
    let _ = f.git(&["mv", "old.txt", "moved.txt"]);
    // 6: staged, then changed again in the work tree.
    f.write_bytes("mm.txt", b"mm staged\n");
    let _ = f.git(&["add", "mm.txt"]);
    f.write_bytes("mm.txt", b"mm worktree\n");
    // 7: mode change only.
    let script = f.root().join("run.sh");
    let mut mode = std::fs::metadata(&script).unwrap().permissions();
    mode.set_mode(0o755);
    std::fs::set_permissions(&script, mode).unwrap();
    // 8: deleted and staged.
    let _ = f.git(&["rm", "-q", "gone.txt"]);
    f
}

/// The status letter of a serialized `FileStatus`; a space when there is no change.
fn letter(v: &Value) -> String {
    match v.as_str() {
        Some("added") => "A",
        Some("modified") => "M",
        Some("deleted") => "D",
        Some("renamed") => "R",
        Some("copied") => "C",
        Some("type_changed") => "T",
        _ => " ",
    }
    .to_owned()
}

/// Entries of a status response.
fn server_entries(body: &Value) -> Entries {
    body["status"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let path = e["path"].as_str().unwrap().to_owned();
            if e["untracked"] == json!(true) {
                (path, "?".to_owned(), "?".to_owned())
            } else {
                (path, letter(&e["index"]), letter(&e["worktree"]))
            }
        })
        .collect()
}

/// Entries of `git status --porcelain=v1 -z`; the original path of a rename record is skipped.
fn porcelain(f: &FixtureRepo) -> Entries {
    let out = f.git(&["status", "--porcelain=v1", "-z", "-unormal"]);
    let mut it = out.split('\0').filter(|s| !s.is_empty());
    let mut set = Entries::new();
    while let Some(rec) = it.next() {
        let (xy, rest) = rec.split_at(2);
        let (x, y) = xy.split_at(1);
        if x == "R" || x == "C" {
            it.next();
        }
        set.insert((rest[1..].to_owned(), x.to_owned(), y.to_owned()));
    }
    set
}

/// Entries of `git diff ... --numstat -z`; a rename record is `add\tdel\t\0old\0new`, and binary counts are 0.
fn parse_numstat(out: &str) -> Numstat {
    let mut set = Numstat::new();
    let mut it = out.split('\0');
    while let Some(rec) = it.next() {
        if rec.is_empty() {
            continue;
        }
        let mut parts = rec.splitn(3, '\t');
        let add: u64 = parts.next().unwrap().parse().unwrap_or(0);
        let del: u64 = parts.next().unwrap().parse().unwrap_or(0);
        let mut path = parts.next().unwrap_or("").to_owned();
        if path.is_empty() {
            it.next();
            it.next().unwrap().clone_into(&mut path);
        }
        set.insert((path, add, del));
    }
    set
}

/// Numstat of `git diff --numstat -z <args>`.
fn numstat(f: &FixtureRepo, args: &[&str]) -> Numstat {
    let mut full = vec!["diff", "--numstat", "-z"];
    full.extend_from_slice(args);
    parse_numstat(&f.git(&full))
}

/// Untracked paths of the fixture.
fn untracked(f: &FixtureRepo) -> BTreeSet<String> {
    f.git(&["ls-files", "--others", "--exclude-standard"]).lines().map(str::to_owned).collect()
}

/// Numstat of a listing response, without the untracked files of the work tree.
fn listed(body: &Value, skip: &BTreeSet<String>) -> Numstat {
    body["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["path"].as_str().unwrap().to_owned(),
                e["additions"].as_u64().unwrap(),
                e["deletions"].as_u64().unwrap(),
            )
        })
        .filter(|(path, _, _)| !skip.contains(path))
        .collect()
}

/// Test 1: status equals `git status --porcelain=v1` of the fixture, the branch is `main`, and the revision grows
/// after a touch. Polls with a deadline; the coalesced event lands after 200 ms.
#[tokio::test]
async fn status_matches_porcelain_and_revision_grows_after_touch() {
    let expected = porcelain(&fixture());
    let server = GitTestServer::start_with_fixture(fixture()).await;
    let repo = repo_ref(&server);
    let body = post_ok(&server, routes::GIT_STATUS, json!({ "repo": repo, "all_untracked": false })).await;
    assert_eq!(body["status"]["head"]["branch"], json!("main"));
    assert_eq!(server_entries(&body), expected, "entries equal git status --porcelain=v1");
    let before = body["status"]["revision"].as_u64().unwrap();
    let root = std::fs::canonicalize(server.fixture.root()).unwrap();
    server.server.git.touch(&root);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let body = post_ok(
            &server,
            routes::GIT_STATUS,
            json!({ "repo": repo_ref(&server), "all_untracked": false }),
        )
        .await;
        if body["status"]["revision"].as_u64().unwrap() > before {
            break;
        }
        assert!(Instant::now() < deadline, "revision did not grow after touch");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Test 2: the file list of each scope equals `git diff --numstat` of the same scope. Untracked files are not in
/// git's work-tree diff, so they are left out of the work-tree comparison and checked by the stash test.
#[tokio::test]
async fn diff_files_lists_equal_numstat_per_scope() {
    let f = fixture();
    let skip = untracked(&f);
    let cases: Vec<(Value, Numstat, BTreeSet<String>)> = vec![
        (json!({ "type": "work_tree" }), numstat(&f, &[]), skip.clone()),
        (json!({ "type": "staged" }), numstat(&f, &["--cached"]), BTreeSet::new()),
        (json!({ "type": "head" }), numstat(&f, &["HEAD"]), BTreeSet::new()),
        (json!({ "type": "commit", "rev": "HEAD" }), numstat(&f, &["HEAD~1", "HEAD"]), BTreeSet::new()),
    ];
    let server = GitTestServer::start_with_fixture(f).await;
    for (scope, expected, drop) in cases {
        let body = post_ok(
            &server,
            routes::GIT_DIFF_FILES,
            json!({ "repo": repo_ref(&server), "scope": scope.clone() }),
        )
        .await;
        assert_eq!(listed(&body, &drop), expected, "scope {scope}");
    }
}

/// Test 2 (stash): a stash made with `-u` lists its untracked file as added.
#[tokio::test]
async fn diff_files_stash_scope_includes_untracked_file() {
    let f = fixture();
    let _ = f.git(&["stash", "push", "-u", "-q", "-m", "git19"]);
    let expected =
        parse_numstat(&f.git(&["stash", "show", "--numstat", "-z", "--include-untracked", "stash@{0}"]));
    let server = GitTestServer::start_with_fixture(f).await;
    let body = post_ok(
        &server,
        routes::GIT_DIFF_FILES,
        json!({ "repo": repo_ref(&server), "scope": { "type": "stash", "index": 0 } }),
    )
    .await;
    assert_eq!(listed(&body, &BTreeSet::new()), expected);
    assert!(expected.iter().any(|(path, _, _)| path == "u.txt"), "stash holds the untracked file");
}

/// Test 3: the file diff of a modified file equals what `parse_patch` makes of `git diff` text (token aside); a change
/// on disk changes the token.
#[tokio::test]
async fn diff_file_equals_parsed_git_patch_and_token_follows_disk() {
    let f = fixture();
    let text = f.git(&["diff", "--no-ext-diff", "--no-textconv", "-U3", "--", "f.txt"]);
    let parsed = parse_patch(&text, &PatchLimits { max_files: 1, max_lines: 50_000 }).unwrap();
    let mut expected = serde_json::to_value(&parsed.files[0]).unwrap();
    expected.as_object_mut().unwrap().remove("token");
    let server = GitTestServer::start_with_fixture(f).await;
    let req = json!({ "repo": repo_ref(&server), "scope": { "type": "work_tree" }, "path": "f.txt" });
    let body = post_ok(&server, routes::GIT_DIFF_FILE, req.clone()).await;
    let token = body["token"].as_str().unwrap().to_owned();
    let mut got = body;
    got.as_object_mut().unwrap().remove("token");
    assert_eq!(got, expected, "file diff equals parsed git diff");
    server.fixture.write_bytes("f.txt", b"changed again\n");
    let body = post_ok(&server, routes::GIT_DIFF_FILE, req).await;
    assert_ne!(body["token"].as_str().unwrap(), token, "token follows the disk");
}

/// Test 4: a PNG in the work tree comes back as base64 that decodes to its exact bytes; a symlink path gives 400.
#[tokio::test]
async fn blob_returns_png_bytes_and_refuses_symlink() {
    let f = fixture();
    std::os::unix::fs::symlink("image.png", f.root().join("link.png")).unwrap();
    let server = GitTestServer::start_with_fixture(f).await;
    let work_tree = json!({ "type": "work_tree" });
    let body = post_ok(
        &server,
        routes::GIT_BLOB,
        json!({ "repo": repo_ref(&server), "rev": work_tree.clone(), "path": "image.png" }),
    )
    .await;
    assert_eq!(body["mime"], json!("image/png"));
    let decoded =
        base64::engine::general_purpose::STANDARD.decode(body["image_base64"].as_str().unwrap()).unwrap();
    assert_eq!(decoded, PNG, "base64 decodes to the exact bytes");
    let (status, body) = server
        .post(routes::GIT_BLOB, &json!({ "repo": repo_ref(&server), "rev": work_tree, "path": "link.png" }))
        .await;
    assert_eq!(status, 400, "symlink path is refused: {body}");
}

/// Test 5: log pages (offset 3, limit 3) equal the `git log` slice; limit 0 and 201 give 400.
#[tokio::test]
async fn log_pages_equal_git_log_slices_and_limit_is_bounded() {
    let f = fixture();
    let all: Vec<String> =
        f.git(&["log", "--format=%H", "--date-order"]).lines().map(str::to_owned).collect();
    let server = GitTestServer::start_with_fixture(f).await;
    let body =
        post_ok(&server, routes::GIT_LOG, json!({ "repo": repo_ref(&server), "offset": 3, "limit": 3 }))
            .await;
    let got: Vec<String> =
        body["commits"].as_array().unwrap().iter().map(|c| c["oid"].as_str().unwrap().to_owned()).collect();
    assert_eq!(got, all[3..6].to_vec(), "page equals the git log slice");
    for limit in [0, 201] {
        let (status, body) =
            server.post(routes::GIT_LOG, &json!({ "repo": repo_ref(&server), "limit": limit })).await;
        assert_eq!(status, 400, "limit {limit} is refused: {body}");
    }
}

/// Test 6: bad paths and revisions give 400 and create no file at `/tmp/x`.
#[tokio::test]
async fn bad_paths_and_revs_give_400_and_create_nothing() {
    let server = GitTestServer::start_with_fixture(fixture()).await;
    let marker = std::path::Path::new("/tmp/x");
    let existed = marker.exists();
    let head = json!({ "type": "head" });
    for path in ["../x", "/etc/passwd", "a\\b"] {
        let (status, body) = server
            .post(routes::GIT_BLOB, &json!({ "repo": repo_ref(&server), "rev": head, "path": path }))
            .await;
        assert_eq!(status, 400, "path {path:?} is refused: {body}");
    }
    let rev = json!({ "type": "commit", "rev": "--output=/tmp/x" });
    let (status, body) = server
        .post(routes::GIT_DIFF_FILES, &json!({ "repo": repo_ref(&server), "scope": rev.clone() }))
        .await;
    assert_eq!(status, 400, "option-like revision is refused: {body}");
    let (status, body) = server
        .post(routes::GIT_COMMIT_FILES, &json!({ "repo": repo_ref(&server), "rev": "--output=/tmp/x" }))
        .await;
    assert_eq!(status, 400, "option-like commit revision is refused: {body}");
    let (status, body) = server
        .post(routes::GIT_LOG, &json!({ "repo": repo_ref(&server), "rev": "--output=/tmp/x", "limit": 5 }))
        .await;
    assert_eq!(status, 400, "option-like log revision is refused: {body}");
    let (status, body) = server
        .post(
            routes::GIT_DIFF_FILE,
            &json!({ "repo": repo_ref(&server), "scope": head.clone(), "path": "../x", "context": 0 }),
        )
        .await;
    assert_eq!(status, 400, "bad diff path is refused: {body}");
    let (status, body) = server
        .post(
            routes::GIT_DIFF_FILE,
            &json!({ "repo": repo_ref(&server), "scope": head, "path": "f.txt", "context": 101 }),
        )
        .await;
    assert_eq!(status, 400, "context above 100 is refused: {body}");
    assert_eq!(marker.exists(), existed, "no file was created at /tmp/x");
}

/// Test 7: a session reference answers the same as the project reference; an unknown project is 404.
#[tokio::test]
async fn session_reference_matches_project_and_unknown_project_is_404() {
    let f = fixture();
    let root = std::fs::canonicalize(f.root()).unwrap().display().to_string();
    let server = GitTestServer::start_with_fixture(f).await;
    let (status, body) =
        server.post(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "cwd": root })).await;
    assert_eq!(status, 200, "session created: {body}");
    let session = json!({ "type": "session", "session_id": body["id"].clone(), "worktree": null });
    let head = json!({ "type": "head" });
    let by_project =
        post_ok(&server, routes::GIT_DIFF_FILES, json!({ "repo": repo_ref(&server), "scope": head.clone() }))
            .await;
    let by_session =
        post_ok(&server, routes::GIT_DIFF_FILES, json!({ "repo": session, "scope": head.clone() })).await;
    assert_eq!(by_session, by_project, "session and project references answer alike");
    let unknown = json!({ "type": "project", "project_id": "no-such-project", "worktree": null });
    let (status, body) =
        server.post(routes::GIT_DIFF_FILES, &json!({ "repo": unknown, "scope": head })).await;
    assert_eq!(status, 404, "unknown project is 404: {body}");
}
