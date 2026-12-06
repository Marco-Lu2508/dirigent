//! CX7 acceptance tests: import writes a read-only session, lossy formats are refused, auth and CSRF apply.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use dirigent_history::export::envelope::{Envelope, write_envelope};
use dirigent_protocol::routes;
use dirigent_types::{
    AgentId, MessageId, SessionEventKind, SessionId, SessionInfo, SessionState, Transcript, TranscriptItem,
};
use serde_json::{Value, json};
use support::{Client, TestServer};

/// Multipart boundary used by every upload in this file.
const BOUNDARY: &str = "dirigent-cx7-boundary";

/// Builds a multipart body with one `file` field.
fn multipart(file_name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n").as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// The multipart content type header value.
fn content_type() -> String {
    format!("multipart/form-data; boundary={BOUNDARY}")
}

/// POSTs an upload with the test client's CSRF header and the multipart content type.
async fn upload(client: &Client, file_name: &str, bytes: &[u8]) -> (u16, Vec<u8>) {
    let ct = content_type();
    client.post_bytes(routes::SESSION_IMPORT, &[("content-type", &ct)], multipart(file_name, bytes)).await
}

/// A transcript of user and agent messages, as an envelope with the given title.
fn envelope(title: &str, count: usize) -> Envelope {
    let mut transcript = Transcript::new();
    for index in 0..count {
        let id = MessageId::new(format!("m{index}"));
        transcript.items.push(if index % 2 == 0 {
            TranscriptItem::UserMessage { id, text: format!("question {index}"), attachments: vec![] }
        } else {
            TranscriptItem::AgentMessage { id, text: format!("answer {index}") }
        });
    }
    Envelope {
        source_agent: "mock".into(),
        title: title.into(),
        exported_at: "1".into(),
        natives: vec![None; count],
        transcript,
    }
}

/// The JSONL bytes of a fixture session with `count` items.
fn jsonl(count: usize) -> Vec<u8> {
    write_envelope(&envelope("Fixture", count)).expect("write envelope")
}

/// Stored sessions as `(id, origin)` pairs, read through the store the server uses.
fn sessions(server: &TestServer) -> Vec<(SessionId, String)> {
    server
        .app
        .store
        .list_sessions()
        .expect("list sessions")
        .into_iter()
        .map(|info| {
            let origin = server.app.store.session_origin(&info.id).expect("origin").origin;
            (info.id, origin)
        })
        .collect()
}

/// Session id from an import answer.
fn created_id(body: &Value) -> SessionId {
    SessionId::new(body["session_id"].as_str().expect("session_id").to_owned())
}

/// 1. Upload a JSONL export: 200; the session is `imported`; the event count equals the source.
#[tokio::test]
async fn t1_import_creates_imported_session_with_every_event() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, bytes) = upload(&client, "fixture.jsonl", &jsonl(4)).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let id = created_id(&body);
    let origin = server.app.store.session_origin(&id).expect("origin").origin;
    assert_eq!(origin, "imported");
    let listed = sessions(&server);
    assert!(listed.iter().any(|(sid, origin)| sid == &id && origin == "imported"));
    let events = server.app.store.load_events(&id).expect("events");
    let items = events.iter().filter(|event| matches!(event, SessionEventKind::ItemAdded(_))).count();
    assert_eq!(items, 4, "every transcript item is stored as one event");
}

/// 2. Markdown upload: 400 with the lossy-format message; no session is created.
#[tokio::test]
async fn t2_markdown_upload_is_refused_and_creates_nothing() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let before = sessions(&server).len();
    let (status, bytes) = upload(&client, "notes.md", b"# Title\n\nbody\n").await;
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&bytes));
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("Markdown"), "the error names the lossy format: {text}");
    assert_eq!(sessions(&server).len(), before, "no session created");
}

/// 3. The same JSONL twice: two sessions with different ids; the first keeps its events.
#[tokio::test]
async fn t3_same_file_twice_makes_two_independent_sessions() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let file = jsonl(3);
    let (status_a, bytes_a) = upload(&client, "fixture.jsonl", &file).await;
    let (status_b, bytes_b) = upload(&client, "fixture.jsonl", &file).await;
    assert_eq!(status_a, 200);
    assert_eq!(status_b, 200);
    let first = created_id(&serde_json::from_slice(&bytes_a).unwrap());
    let second = created_id(&serde_json::from_slice(&bytes_b).unwrap());
    assert_ne!(first, second, "each import creates a new session");
    let first_events = server.app.store.load_events(&first).expect("first events");
    let second_events = server.app.store.load_events(&second).expect("second events");
    assert_eq!(first_events.len(), second_events.len());
    assert_eq!(first_events.len(), 3, "the first session is unchanged by the second import");
}

/// 4. Unauthenticated upload: 401; no session is created.
#[tokio::test]
async fn t4_unauthenticated_upload_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let before = sessions(&server).len();
    let http = reqwest::Client::new();
    let resp = http
        .post(format!("{}{}", server.url(""), routes::SESSION_IMPORT))
        .header("content-type", content_type())
        .body(multipart("fixture.jsonl", &jsonl(2)))
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status().as_u16(), 401);
    assert_eq!(sessions(&server).len(), before, "no session created");
    drop(client);
}

/// 5. Upload without the CSRF header: 403; no session is created.
#[tokio::test]
async fn t5_upload_without_csrf_is_forbidden() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let before = sessions(&server).len();
    let resp = reqwest::Client::new()
        .post(format!("{}{}", client.base, routes::SESSION_IMPORT))
        .header("cookie", &client.cookie)
        .header("content-type", content_type())
        .body(multipart("fixture.jsonl", &jsonl(2)))
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status().as_u16(), 403);
    assert_eq!(sessions(&server).len(), before, "no session created");
}

/// 6. An imported session refuses a prompt with 409 and no driver receives it.
#[tokio::test]
async fn t6_imported_session_refuses_prompt_and_resume() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, bytes) = upload(&client, "fixture.jsonl", &jsonl(2)).await;
    let id = created_id(&serde_json::from_slice(&bytes).unwrap());
    let (status, body) =
        client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "hello" })).await;
    assert_eq!(status, 409, "{body}");
    assert!(body["message"].as_str().unwrap_or_default().contains("read-only"), "{body}");
    let (status, _) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 409);
}

/// Keeps the stored state of a session observable in tests: an imported session is `Closed`.
#[tokio::test]
async fn t7_imported_session_is_closed_and_has_no_agent_session_id() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, bytes) = upload(&client, "fixture.jsonl", &jsonl(1)).await;
    let id = created_id(&serde_json::from_slice(&bytes).unwrap());
    let info: SessionInfo = server.app.store.get_session(&id).expect("get").expect("row");
    assert_eq!(info.state, SessionState::Closed);
    assert!(info.agent_session_id.is_none());
    assert_eq!(info.agent_id, AgentId::new("imported"));
}
