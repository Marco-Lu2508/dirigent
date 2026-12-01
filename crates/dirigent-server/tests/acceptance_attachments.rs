//! CV-13 acceptance tests: upload and sniffing, serving, limits, prompt resolution, linking, garbage collection and
//! the access rules of the attachment routes.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines, clippy::doc_markdown)]
mod support;

use std::fmt::Write as _;
use std::path::Path;

use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::{ATTACHMENT_FILENAME_HEADER, ATTACHMENT_KIND_HEADER, CSRF_HEADER, routes};
use dirigent_server::app::AppState;
use dirigent_server::attachments::{collect_garbage, content_path};
use dirigent_server::config::ServerConfig;
use dirigent_store::{AttachmentRecord, Store};
use dirigent_types::{
    AgentCapabilities, AgentId, AttachmentId, AttachmentKind, AttachmentMeta, SessionId, SessionInfo,
    SessionState,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::mock::MockDriver;
use support::ws::{Events, FRAME_WAIT};
use support::{Client, TestOptions, TestServer};

/// One day in milliseconds: the age after which unreferenced attachments are collected.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// A fixed clock for the garbage collection test, in milliseconds since the Unix epoch.
const NOW_MS: i64 = 1_800_000_000_000;
/// The magic bytes of a PNG file.
const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
/// A 1x1 PNG image, as hex.
const PNG_HEX: &str = "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360f8cfc0f01f0005000201a37d80370000000049454e44ae426082";

/// The bytes of the 1x1 PNG.
fn png() -> Vec<u8> {
    hex(PNG_HEX)
}

/// Decodes a string of hex digit pairs.
fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

/// `magic` padded with zero bytes to `len` bytes.
fn padded(magic: &[u8], len: usize) -> Vec<u8> {
    let mut bytes = magic.to_vec();
    bytes.resize(len, 0);
    bytes
}

/// SHA-256 of the bytes as lowercase hex.
fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Number of regular files under the attachment directory of a data directory.
fn stored_files(data_dir: &Path) -> usize {
    fn walk(path: &Path) -> usize {
        let Ok(entries) = std::fs::read_dir(path) else { return 0 };
        entries
            .filter_map(Result::ok)
            .map(|entry| if entry.path().is_dir() { walk(&entry.path()) } else { 1 })
            .sum()
    }
    walk(&data_dir.join("attachments"))
}

/// The value of a response header as text.
fn header_of(response: &reqwest::Response, name: &str) -> String {
    response.headers()[name].to_str().unwrap().to_owned()
}

/// Whether a frame is a `state_changed` event to `state`.
fn is_state(frame: &Value, state: &str) -> bool {
    frame["type"] == "event"
        && frame["event"]["kind"]["type"] == "state_changed"
        && frame["event"]["kind"]["data"]["state"] == state
}

/// Creates a session on `agent`, waits until it is idle, and answers the client, the event stream and the id.
async fn idle_session(server: &TestServer, agent: &str) -> (Client, Events, String) {
    let client = Client::pair(server).await;
    let seq0 = server.hub.server_seq();
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": agent })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().unwrap().to_owned();
    let mut events = Events::open(server, Some(seq0)).await;
    events.wait_for("the new session to become idle", |m| is_state(m, "idle"), FRAME_WAIT).await;
    (client, events, id)
}

/// Uploads a raw body with the given content type, file name and optional kind; answers status and parsed body.
async fn send_upload(
    client: &Client,
    content_type: &str,
    name: &str,
    kind: Option<&str>,
    body: Vec<u8>,
) -> (u16, Value) {
    let mut request = client
        .http
        .post(format!("{}{}", client.base, routes::ATTACHMENT_UPLOAD))
        .header(CSRF_HEADER, client.csrf.as_str())
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .header(ATTACHMENT_FILENAME_HEADER, name)
        .body(body);
    if let Some(kind) = kind {
        request = request.header(ATTACHMENT_KIND_HEADER, kind);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json::<Value>().await.unwrap_or(Value::Null))
}

/// Uploads as `application/octet-stream` without a kind header.
async fn upload(client: &Client, name: &str, body: Vec<u8>) -> (u16, Value) {
    send_upload(client, "application/octet-stream", name, None, body).await
}

/// Uploads a file that must be accepted; answers its id.
async fn upload_ok(client: &Client, name: &str, body: Vec<u8>) -> String {
    let (status, meta) = upload(client, name, body).await;
    assert_eq!(status, 200, "upload of {name} must be accepted");
    meta["id"].as_str().unwrap().to_owned()
}

/// `GET` of an attachment with the client's cookie.
async fn fetch(client: &Client, id: &str) -> reqwest::Response {
    let path = routes::ATTACHMENT_GET.replace("{id}", id);
    client.http.get(format!("{}{path}", client.base)).send().await.unwrap()
}

/// Test 1: a 1x1 PNG is an image; GET returns the same bytes inline with the image type and the cache headers.
#[tokio::test]
async fn png_upload_is_an_image_and_is_served_inline_with_its_bytes() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let bytes = png();
    let (status, meta) = upload(&client, "dot.png", bytes.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(meta["kind"], "image");
    assert_eq!(meta["mime"], "image/png");
    assert_eq!(meta["size"], json!(bytes.len()));
    let response = fetch(&client, meta["id"].as_str().unwrap()).await;
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(header_of(&response, "content-type"), "image/png");
    assert_eq!(header_of(&response, "content-disposition"), "inline");
    assert_eq!(header_of(&response, "x-content-type-options"), "nosniff");
    assert_eq!(header_of(&response, "cache-control"), "private, max-age=31536000, immutable");
    assert!(response.headers().contains_key("etag"));
    assert_eq!(response.bytes().await.unwrap().to_vec(), bytes);
}

/// Test 2: the declared type is ignored; the content decides the image type.
#[tokio::test]
async fn declared_type_is_ignored_and_content_decides_the_image_type() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let cases = [
        ("a.txt", png(), "image/png"),
        ("a.bin", padded(&[0xFF, 0xD8, 0xFF, 0xE0], 64), "image/jpeg"),
        ("a.gif", padded(b"GIF89a", 64), "image/gif"),
        ("a.webp", padded(b"RIFF\0\0\0\0WEBPVP8 ", 64), "image/webp"),
    ];
    for (name, bytes, mime) in cases {
        let (status, meta) = send_upload(&client, "text/plain", name, None, bytes).await;
        assert_eq!(status, 200, "{name} must be accepted");
        assert_eq!(meta["kind"], "image", "{name}");
        assert_eq!(meta["mime"], mime, "{name}");
    }
}

/// Test 3: a UTF-8 file is text and is served as a plain-text attachment, even when it holds markup.
#[tokio::test]
async fn utf8_file_is_text_served_as_a_plain_text_attachment() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let bytes = b"<script>alert(1)</script>\n".to_vec();
    let (status, meta) = upload(&client, "page.html", bytes.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(meta["kind"], "text");
    assert_eq!(meta["mime"], "text/plain");
    let response = fetch(&client, meta["id"].as_str().unwrap()).await;
    assert_eq!(header_of(&response, "content-type"), "text/plain; charset=utf-8");
    assert_eq!(header_of(&response, "content-disposition"), "attachment");
    assert_eq!(header_of(&response, "x-content-type-options"), "nosniff");
    assert_eq!(response.bytes().await.unwrap().to_vec(), bytes);
}

/// Test 4: empty, PDF-like, NUL-containing and invalid UTF-8 bodies are refused with 400 and store nothing.
#[tokio::test]
async fn unsupported_bodies_are_refused_and_nothing_is_stored() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let cases = [
        ("empty.txt", Vec::new()),
        ("doc.pdf", b"%PDF-1.4\n\x80\x81\x82 binary".to_vec()),
        ("nul.txt", b"text\0with nul".to_vec()),
        ("bad.txt", vec![0x41, 0xFF, 0xFE]),
    ];
    for (name, body) in cases {
        let (status, _) = upload(&client, name, body).await;
        assert_eq!(status, 400, "{name} must be refused");
    }
    assert_eq!(stored_files(&server.data_dir), 0);
}

/// Test 5: with 2 KiB limits in the settings, an image and a text file above them are refused and no file is written.
#[tokio::test]
async fn files_above_the_configured_limits_are_refused_without_a_file() {
    let settings = json!({ "attachments": { "max_image_bytes": 2048, "max_text_bytes": 2048 } });
    let server =
        TestServer::start_with(TestOptions { settings: Some(settings), ..TestOptions::default() }).await;
    let client = Client::pair(&server).await;
    let (status, _) = upload(&client, "big.png", padded(&PNG_MAGIC, 3000)).await;
    assert_eq!(status, 400);
    let (status, _) = upload(&client, "big.txt", vec![b'a'; 3000]).await;
    assert_eq!(status, 400);
    assert_eq!(stored_files(&server.data_dir), 0);
    let (status, _) = upload(&client, "fits.png", padded(&PNG_MAGIC, 2048)).await;
    assert_eq!(status, 200, "a file exactly at the limit is accepted");
}

/// Test 6: hostile names are cut to their last path segment and 120 characters; files stay inside the data directory.
#[tokio::test]
async fn file_names_are_sanitised_and_written_only_inside_the_data_directory() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, meta) = upload(&client, "..%2F..%2Fetc%2Fpasswd", b"x\n".to_vec()).await;
    assert_eq!(status, 200);
    assert_eq!(meta["name"], "passwd");
    let long = "a".repeat(300);
    let (status, meta) = upload(&client, &long, b"y\n".to_vec()).await;
    assert_eq!(status, 200);
    assert_eq!(meta["name"].as_str().unwrap().chars().count(), 120);
    assert_eq!(stored_files(&server.data_dir), 2);
    assert!(server.data_dir.join("attachments").is_dir());
}

/// Test 7: a prompt with the image to an image-capable echo mock: the driver gets the same bytes, the user message
/// carries the metadata, and after a restart the bytes are still served.
#[tokio::test]
async fn prompt_with_image_reaches_the_agent_and_survives_a_restart() {
    let driver = MockDriver::builder("mock")
        .capabilities(AgentCapabilities { image_prompts: true, cancel: true, ..AgentCapabilities::default() })
        .build();
    let prompts = driver.prompts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let (client, mut events, id) = idle_session(&server, "mock").await;
    let bytes = png();
    let attachment = upload_ok(&client, "dot.png", bytes.clone()).await;
    let (status, _) = client
        .post_json(
            routes::PROMPT,
            &json!({ "session_id": id, "text": "echo look", "attachments": [attachment] }),
        )
        .await;
    assert_eq!(status, 200);
    events.wait_for("the turn to end", |m| is_state(m, "idle"), FRAME_WAIT).await;

    let received = prompts.snapshot();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].attachments.len(), 1);
    assert_eq!(*received[0].attachments[0].data, bytes, "the driver must receive the uploaded bytes");
    assert_eq!(received[0].attachments[0].meta.mime, "image/png");

    let (_, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    let message = transcript["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "user_message")
        .expect("a user message");
    assert_eq!(message["attachments"][0]["id"], attachment.as_str());
    assert_eq!(message["attachments"][0]["kind"], "image");
    // A linked attachment is never collected, even with a clock far in the future.
    let store = Store::open(&server.data_dir.join("dirigent.sqlite3")).unwrap();
    assert!(store.attachment_gc(i64::MAX).unwrap().is_empty(), "a linked attachment is not collected");

    let dir = server.shutdown();
    let restarted = TestServer::start_on(Some(dir)).await;
    let client = Client::pair(&restarted).await;
    let response = fetch(&client, &attachment).await;
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.bytes().await.unwrap().to_vec(), bytes);
}

/// Test 8: a prompt with an image to a mock without image support answers 422 with the sentence; nothing is sent
/// and the attachment stays unreferenced (collecting it with a far-future clock removes its row).
#[tokio::test]
async fn image_for_an_agent_without_image_support_is_refused_and_stays_unreferenced() {
    let driver = MockDriver::new("mock", true);
    let prompts = driver.prompts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let (client, _events, id) = idle_session(&server, "mock").await;
    let attachment = upload_ok(&client, "dot.png", png()).await;
    let (status, error) = client
        .post_status(
            routes::PROMPT,
            &json!({ "session_id": id, "text": "echo look", "attachments": [attachment] }),
        )
        .await;
    assert_eq!(status, 422);
    let error = error.expect("an error body");
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert_eq!(error.message, "This agent does not accept images.");
    assert!(prompts.snapshot().is_empty(), "nothing may reach the agent");

    let store = dirigent_store::Store::open(&server.data_dir.join("dirigent.sqlite3")).unwrap();
    let removed = store.attachment_gc(i64::MAX).unwrap();
    assert_eq!(removed.len(), 1, "the refused attachment must still be unreferenced");
}

/// Test 9: an unknown id is 404; nine attachments are 400; a total above the message limit is 400.
#[tokio::test]
async fn unknown_too_many_and_too_large_are_refused() {
    let settings = json!({ "attachments": { "max_image_bytes": 2048, "max_total_bytes": 4096 } });
    let server =
        TestServer::start_with(TestOptions { settings: Some(settings), ..TestOptions::default() }).await;
    let (client, _events, id) = idle_session(&server, "mock").await;

    let (status, _) = client
        .post_json(routes::PROMPT, &json!({ "session_id": id, "text": "hi", "attachments": ["no-such-id"] }))
        .await;
    assert_eq!(status, 404);

    let mut nine = Vec::new();
    for n in 0..9 {
        nine.push(upload_ok(&client, &format!("t{n}.txt"), format!("file {n}\n").into_bytes()).await);
    }
    let (status, _) = client
        .post_json(routes::PROMPT, &json!({ "session_id": id, "text": "hi", "attachments": nine }))
        .await;
    assert_eq!(status, 400);

    let mut three = Vec::new();
    for n in 0..3 {
        three.push(upload_ok(&client, &format!("p{n}.png"), padded(&PNG_MAGIC, 1500)).await);
    }
    let (status, _) = client
        .post_json(routes::PROMPT, &json!({ "session_id": id, "text": "hi", "attachments": three }))
        .await;
    assert_eq!(status, 400, "4500 bytes is above the 4096-byte message limit");
}

/// Test 10: upload without the CSRF header is 403; GET without a cookie is 401; GET of an unknown id is 404.
#[tokio::test]
async fn access_rules_of_the_attachment_routes() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    // The paired client's cookie store sends the session cookie; only the CSRF header is left out.
    let response = client
        .http
        .post(format!("{}{}", client.base, routes::ATTACHMENT_UPLOAD))
        .header(ATTACHMENT_FILENAME_HEADER, "a.txt")
        .body(b"hello\n".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);

    let anonymous = reqwest::Client::new()
        .get(format!("{}{}", client.base, routes::ATTACHMENT_GET.replace("{id}", "any")))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);

    let missing = fetch(&client, "00000000-0000-0000-0000-000000000000").await;
    assert_eq!(missing.status().as_u16(), 404);
}

/// Test 12: two uploads of the same bytes make two rows and one file; both rows are served.
#[tokio::test]
async fn identical_bytes_make_two_rows_and_one_file() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let first = upload_ok(&client, "a.txt", b"same bytes\n".to_vec()).await;
    let second = upload_ok(&client, "b.txt", b"same bytes\n".to_vec()).await;
    assert_ne!(first, second);
    assert_eq!(stored_files(&server.data_dir), 1);
    for id in [&first, &second] {
        let response = fetch(&client, id).await;
        assert_eq!(response.bytes().await.unwrap().to_vec(), b"same bytes\n");
    }
}

/// Test 11: garbage collection with a fixed clock. An old unreferenced row and its file go; a referenced row stays;
/// a file shared by two rows stays until the last row is gone.
#[tokio::test]
async fn garbage_collection_removes_only_old_unreferenced_rows_and_last_files() {
    let dir = tempfile::tempdir().unwrap();
    let config = ServerConfig::new(dir.path().to_path_buf());
    let store = Store::open(&config.database_path()).unwrap();
    let state = AppState::new(config.clone(), store, Vec::new());
    let store = &state.store;
    let session = SessionId::new("gc-session");
    store
        .insert_session(&SessionInfo {
            id: session.clone(),
            agent_id: AgentId::new("mock"),
            title: "gc".to_owned(),
            cwd: "/".to_owned(),
            state: SessionState::Idle,
            created_at_ms: NOW_MS,
            updated_at_ms: NOW_MS,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        })
        .unwrap();

    let write = |bytes: &[u8]| -> String {
        let hash = sha256_hex(bytes);
        let path = content_path(dir.path(), &hash).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        hash
    };
    let row = |id: &str, hash: &str, created_at_ms: i64| AttachmentRecord {
        meta: AttachmentMeta {
            id: AttachmentId::new(id),
            name: format!("{id}.txt"),
            mime: "text/plain".to_owned(),
            kind: AttachmentKind::Text,
            size: 1,
        },
        sha256: hash.to_owned(),
        created_at_ms,
    };
    let old = NOW_MS - 2 * DAY_MS;

    let lone_hash = write(b"lone\n");
    store.attachment_insert(&row("lone", &lone_hash, old)).unwrap();
    let kept_hash = write(b"kept\n");
    store.attachment_insert(&row("kept", &kept_hash, old)).unwrap();
    store.attachment_link(&[AttachmentId::new("kept")], &session).unwrap();
    let shared_hash = write(b"shared\n");
    store.attachment_insert(&row("shared-free", &shared_hash, old)).unwrap();
    store.attachment_insert(&row("shared-held", &shared_hash, old)).unwrap();
    store.attachment_link(&[AttachmentId::new("shared-held")], &session).unwrap();

    let removed = collect_garbage(&state, NOW_MS).unwrap();
    assert_eq!(removed, 1, "only the lone file leaves the disk");
    assert!(store.attachment_get(&AttachmentId::new("lone")).unwrap().is_none());
    assert!(store.attachment_get(&AttachmentId::new("shared-free")).unwrap().is_none());
    assert!(store.attachment_get(&AttachmentId::new("kept")).unwrap().is_some());
    assert!(!content_path(dir.path(), &lone_hash).unwrap().exists());
    assert!(content_path(dir.path(), &kept_hash).unwrap().exists());
    assert!(
        content_path(dir.path(), &shared_hash).unwrap().exists(),
        "the held row still names the shared file"
    );

    let deleted_hashes = store.delete_session_full(&session).unwrap();
    dirigent_server::attachments::remove_files(&state, deleted_hashes);
    assert!(
        !content_path(dir.path(), &shared_hash).unwrap().exists(),
        "the last row is gone, so is its file"
    );
}
