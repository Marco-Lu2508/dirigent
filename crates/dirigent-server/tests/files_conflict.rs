//! ED18 acceptance tests: the save conflict (409 with the version on disk only) and the reload flow, through the real
//! HTTP stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use dirigent_protocol::routes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{Client, TestOptions, TestServer};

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

/// The fixture project: `src/a.rs` with two lines of text.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    (tmp, root)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// The body of `FILES_SAVE` for `path` with the given text and expected version.
fn save_body(id: &str, path: &str, text: &str, expected: &Value) -> Value {
    json!({ "root": id, "path": path, "text": text, "expected": expected, "line_ending": "lf" })
}

/// Opens `path` through `FILES_OPEN` and returns the version of the snapshot.
async fn open_version(client: &Client, id: &str, path: &str) -> Value {
    let (status, body) = client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": path })).await;
    assert_eq!(status, 200, "{body}");
    body["snapshot"]["version"].clone()
}

/// Test 1: a stale save gives 409 whose `current` hash is the SHA-256 of the bytes on disk; nothing is written.
#[tokio::test]
async fn stale_save_gives_409_with_the_version_on_disk() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let expected = open_version(&client, &id, "src/a.rs").await;
    fs::write(root.join("src/a.rs"), "fn z() {}\nfn y() {}\n").unwrap();
    let on_disk = fs::read(root.join("src/a.rs")).unwrap();

    let body = save_body(&id, "src/a.rs", "lost\n", &expected);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 409, "{resp}");
    assert_eq!(resp["code"], "conflict");
    assert_eq!(resp["current"]["sha256_hex"], sha256_hex(&on_disk));
    assert_eq!(resp["current"]["size"], on_disk.len());
    assert_eq!(fs::read(root.join("src/a.rs")).unwrap(), on_disk, "the file on disk is unchanged");
}

/// Test 2: the 409 body has exactly the keys `code` and `current`, and the version has exactly its three fields:
/// no `text` key anywhere.
#[tokio::test]
async fn conflict_body_has_no_contents() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let expected = open_version(&client, &id, "src/a.rs").await;
    fs::write(root.join("src/a.rs"), "changed by an agent\n").unwrap();

    let body = save_body(&id, "src/a.rs", "lost\n", &expected);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 409, "{resp}");
    let keys: BTreeSet<&str> = resp.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, BTreeSet::from(["code", "current"]), "{resp}");
    let version_keys: BTreeSet<&str> =
        resp["current"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(version_keys, BTreeSet::from(["modified_ms", "sha256_hex", "size"]), "{resp}");
    assert!(!resp.to_string().contains("changed by an agent"), "the file contents leaked: {resp}");
}

/// Test 3: a save with `overwrite: true` after the same stale version writes the new bytes and returns 200 with the
/// new version.
#[tokio::test]
async fn overwrite_after_conflict_writes_the_new_bytes() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let expected = open_version(&client, &id, "src/a.rs").await;
    fs::write(root.join("src/a.rs"), "changed by an agent\n").unwrap();

    let mut body = save_body(&id, "src/a.rs", "mine\n", &expected);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 409, "{resp}");

    body["overwrite"] = json!(true);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 200, "{resp}");
    let on_disk = fs::read(root.join("src/a.rs")).unwrap();
    assert_eq!(on_disk, b"mine\n", "the overwrite must write the new bytes");
    assert_eq!(resp["version"]["sha256_hex"], sha256_hex(&on_disk));
}

/// Test 4: after a 409, `FILES_OPEN` returns the on-disk text and a version that the following save accepts.
#[tokio::test]
async fn reload_after_conflict_gives_a_version_the_next_save_accepts() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let stale = open_version(&client, &id, "src/a.rs").await;
    fs::write(root.join("src/a.rs"), "fn agent() {}\n").unwrap();

    let body = save_body(&id, "src/a.rs", "mine\n", &stale);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 409, "{resp}");

    let (status, opened) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "src/a.rs" })).await;
    assert_eq!(status, 200, "{opened}");
    assert_eq!(opened["text"], "fn agent() {}\n", "reload returns the on-disk text");
    assert_eq!(opened["snapshot"]["version"]["sha256_hex"], resp["current"]["sha256_hex"]);

    let body = save_body(&id, "src/a.rs", "fn agent() {}\nfn mine() {}\n", &opened["snapshot"]["version"]);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 200, "{resp}");
    assert_eq!(fs::read_to_string(root.join("src/a.rs")).unwrap(), "fn agent() {}\nfn mine() {}\n");
}

/// Test 5: two saves with the same expected version, sent together: exactly one wins, the other gets 409, and the
/// file is never corrupt. Repeated 20 times with a fresh file each time.
#[tokio::test]
async fn concurrent_saves_with_one_version_let_exactly_one_win() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    for round in 0..20 {
        fs::write(root.join("src/a.rs"), format!("fn start() {{ {round} }}\n")).unwrap();
        let expected = open_version(&client, &id, "src/a.rs").await;
        let first = format!("fn first() {{ {round} }}\n");
        let second = format!("fn second() {{ {round} }}\n");
        let body_one = save_body(&id, "src/a.rs", &first, &expected);
        let body_two = save_body(&id, "src/a.rs", &second, &expected);
        let (one, two) = tokio::join!(
            client.post_json(routes::FILES_SAVE, &body_one),
            client.post_json(routes::FILES_SAVE, &body_two),
        );
        let mut statuses = [one.0, two.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 409], "round {round}: {one:?} / {two:?}");
        let winner = if one.0 == 200 { first } else { second };
        let on_disk = fs::read_to_string(root.join("src/a.rs")).unwrap();
        assert_eq!(on_disk, winner, "round {round}: the file holds exactly the winning text");
    }
}

/// Test 6: a conflict on a file above the 10 MiB cap answers with the version only: the response is small.
#[tokio::test]
async fn conflict_on_a_file_above_the_cap_sends_only_the_version() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let big = vec![b'x'; 10 * 1024 * 1024 + 1];
    fs::write(root.join("src/big.txt"), &big).unwrap();
    let stale = json!({ "size": 1, "modified_ms": 0, "sha256_hex": "00" });

    let body = save_body(&id, "src/big.txt", "mine\n", &stale);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 409, "{resp}");
    assert_eq!(resp["current"]["size"], big.len());
    assert_eq!(resp["current"]["sha256_hex"], sha256_hex(&big));
    assert!(
        resp.to_string().len() < 1024,
        "the 409 body must not carry the file: {} bytes",
        resp.to_string().len()
    );
    assert_eq!(fs::metadata(root.join("src/big.txt")).unwrap().len(), big.len() as u64, "nothing written");
}

/// Test 7 (overwrite of a file deleted meanwhile): keeps today's behaviour, 404, and creates nothing.
#[tokio::test]
async fn overwrite_of_a_deleted_file_gives_404_and_creates_nothing() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let expected = open_version(&client, &id, "src/a.rs").await;
    fs::remove_file(root.join("src/a.rs")).unwrap();

    let mut body = save_body(&id, "src/a.rs", "mine\n", &expected);
    body["overwrite"] = json!(true);
    let (status, resp) = client.post_json(routes::FILES_SAVE, &body).await;
    assert_eq!(status, 404, "{resp}");
    assert!(!root.join("src/a.rs").exists(), "overwrite must not recreate the deleted file");
}
