//! ED14 acceptance tests: the files list, stat, open and save handlers, through the real HTTP stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_protocol::routes;
use serde_json::json;
use sha2::{Digest, Sha256};
use support::{Client, TestOptions, TestServer};

/// Synthetic PNG: the signature and filler bytes.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic";

/// Starts a server with `root` registered as the only project root, pairs a client and adds `root` as a project.
async fn start(root: &Path) -> (TestServer, Client, String) {
    let canonical = fs::canonicalize(root).unwrap().display().to_string();
    let options = TestOptions {
        settings: Some(json!({ "general": { "project_roots": [canonical] } })),
        ..TestOptions::default()
    };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": root.display().to_string() })).await;
    assert_eq!(status, 200, "adding the project: {body}");
    let id = body["id"].as_str().unwrap().to_owned();
    (server, client, id)
}

/// Builds the fixture project: `src/a.rs`, `mix/{a.rs,img.png,zdir/}`, a symlink out of the root, and `outside/`.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("mix/zdir")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    fs::write(root.join("mix/a.rs"), "x\n").unwrap();
    fs::write(root.join("mix/img.png"), PNG).unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "OUTSIDE-SECRET\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("link.txt")).unwrap();
    (tmp, root)
}

/// POSTs raw bytes with an optional CSRF header and returns the status and parsed body.
async fn raw_post(client: &Client, path: &str, csrf: bool, body: Vec<u8>) -> (u16, Vec<u8>) {
    let mut request = client
        .http
        .post(format!("{}{path}", client.base))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    if csrf {
        request = request.header(dirigent_protocol::CSRF_HEADER, &client.csrf);
    }
    let resp = request.send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.bytes().await.unwrap().to_vec())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// Test 1: listing `src` gives one text entry; listing `mix` puts directories first.
#[tokio::test]
async fn list_gives_sorted_entries_with_kinds() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;

    let (status, body) = client.post_json(routes::FILES_LIST, &json!({ "root": id, "path": "src" })).await;
    assert_eq!(status, 200, "{body}");
    let entries = body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{body}");
    assert_eq!(entries[0]["name"], "a.rs");
    assert_eq!(entries[0]["kind"], "text");

    let (status, body) = client.post_json(routes::FILES_LIST, &json!({ "root": id, "path": "mix" })).await;
    assert_eq!(status, 200, "{body}");
    let names: Vec<&str> =
        body["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["zdir", "a.rs", "img.png"], "directories first, then names");
    assert_eq!(body["entries"][2]["kind"], "image");
}

/// Test 1b: an empty path lists the project root itself (the file browser mounts with `path: ""`).
#[tokio::test]
async fn list_with_empty_path_lists_the_root() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;

    let (status, body) = client.post_json(routes::FILES_LIST, &json!({ "root": id, "path": "" })).await;
    assert_eq!(status, 200, "{body}");
    let entries = body["entries"].as_array().unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"src"), "root listing has src: {names:?}");
    assert!(names.contains(&"mix"), "root listing has mix: {names:?}");
    let src = entries.iter().find(|e| e["name"] == "src").unwrap();
    assert_eq!(src["is_dir"], true);
    assert_eq!(src["path"], "src");
}

/// Test 2: open returns the line count and the bytes; an image gives 415.
#[tokio::test]
async fn open_returns_text_and_refuses_images() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;

    let (status, body) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "src/a.rs" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["snapshot"]["text_lines"], 3);
    assert_eq!(body["text"], "fn a() {}\nfn b() {}\n");

    let (status, _) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "mix/img.png" })).await;
    assert_eq!(status, 415);
}

/// Test 3: a save with the matching version writes the file; the response hash is the hash of the new bytes.
#[tokio::test]
async fn save_with_matching_version_writes_the_file() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let (_, opened) = client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "src/a.rs" })).await;
    let body = json!({
        "root": id, "path": "src/a.rs", "text": "fn c() {}\n",
        "expected": opened["snapshot"]["version"], "line_ending": "lf",
    });

    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 200, "{resp}");
    let on_disk = fs::read(root.join("src/a.rs")).unwrap();
    assert_eq!(on_disk, b"fn c() {}\n");
    assert_eq!(resp["version"]["sha256_hex"], sha256_hex(&on_disk));
}

/// Test 4: a stale expected version gives 409 with the current version; the file on disk is unchanged.
#[tokio::test]
async fn save_with_stale_version_gives_conflict_and_keeps_the_file() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let (_, opened) = client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "src/a.rs" })).await;
    // Same size, different content: only the hash differs.
    fs::write(root.join("src/a.rs"), "fn z() {}\nfn y() {}\n").unwrap();
    let before = fs::read(root.join("src/a.rs")).unwrap();
    let body = json!({
        "root": id, "path": "src/a.rs", "text": "lost\n",
        "expected": opened["snapshot"]["version"], "line_ending": "lf",
    });

    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 409, "{resp}");
    assert_eq!(resp["code"], "conflict");
    assert_eq!(resp["current"]["sha256_hex"], sha256_hex(&before));
    assert!(resp["current"].get("text").is_none(), "the conflict body carries no contents");
    assert_eq!(fs::read(root.join("src/a.rs")).unwrap(), before, "the file on disk is unchanged");
}

/// Test 5: `../etc/passwd` gives 400 (invalid path); a literal `%2e%2e/x` name gives 404.
#[tokio::test]
async fn traversal_is_refused_before_any_lookup() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;

    let (status, body) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "../etc/passwd" })).await;
    assert_eq!((status, body["code"].as_str()), (400, Some("bad_request")), "{body}");
    assert_eq!(
        body["message"], "invalid path",
        "the path is refused by validation, not by the root check: {body}"
    );

    let (status, body) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "%2e%2e/x" })).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")), "{body}");
}

/// Test 6: a symlink whose target is outside the root gives 400 and no outside content in the body.
#[tokio::test]
async fn symlink_out_of_the_root_is_refused_without_its_content() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;

    let (status, body) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "link.txt" })).await;
    assert_eq!(status, 400, "{body}");
    assert!(!body.to_string().contains("OUTSIDE-SECRET"), "outside content leaked: {body}");
}

/// Test 7: a POST without the CSRF header gives 403 on every files route that writes.
#[tokio::test]
async fn save_without_csrf_header_gives_403() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let body = json!({ "root": id, "path": "src/a.rs", "text": "x", "expected": {"size": 0, "modified_ms": 0, "sha256_hex": ""}, "line_ending": "lf" });
    let (status, _) = raw_post(&client, routes::FILES_SAVE, false, body.to_string().into_bytes()).await;
    assert_eq!(status, 403);
}

/// Test 8: a save body of 12 MiB + 1 byte gives 413 and leaves the file untouched.
#[tokio::test]
async fn oversized_save_body_gives_413_and_no_write() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let before = fs::read(root.join("src/a.rs")).unwrap();
    let body = vec![b' '; 12 * 1024 * 1024 + 1];
    let (status, _) = raw_post(&client, routes::FILES_SAVE, true, body).await;
    assert_eq!(status, 413);
    assert_eq!(fs::read(root.join("src/a.rs")).unwrap(), before);
    let _ = id;
}

/// Test 9: `stat` with a traversal path gives 400, and `stat` of a symlink whose target is outside the root gives 400
/// with no outside content and no absolute path in the body.
#[tokio::test]
async fn stat_refuses_traversal_and_outside_symlink_without_leaking() {
    let (tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let canonical = fs::canonicalize(&root).unwrap().display().to_string();
    let outside = fs::canonicalize(tmp.path().join("outside")).unwrap().display().to_string();

    let (status, body) =
        client.post_json(routes::FILES_STAT, &json!({ "root": id, "path": "../outside/secret.txt" })).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "invalid path", "{body}");

    let (status, body) =
        client.post_json(routes::FILES_STAT, &json!({ "root": id, "path": "link.txt" })).await;
    assert_eq!(status, 400, "{body}");
    let text = body.to_string();
    assert!(!text.contains("OUTSIDE-SECRET"), "outside content leaked: {body}");
    assert!(!text.contains(&canonical) && !text.contains(&outside), "absolute path leaked: {body}");
}
