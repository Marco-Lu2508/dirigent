//! CX11 acceptance tests: Markdown export through the export route, HTML unchanged, single-use tokens, secrets.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use dirigent_protocol::routes;
use dirigent_store::Store;
use dirigent_types::{
    AgentId, ExportFormat, MessageId, SessionEventKind, SessionId, SessionInfo, SessionState, ToolCall,
    ToolCallId, ToolCallStatus, ToolKind, TranscriptItem,
};
use serde_json::{Value, json};
use support::{Client, TestServer};

/// Inserts a stored, idle session with the given transcript items and returns its id.
fn seed(server: &TestServer, items: Vec<TranscriptItem>, title: &str) -> SessionId {
    let id = SessionId::new(format!("chat-export-{}", uuid_like(title)));
    let info = SessionInfo {
        id: id.clone(),
        agent_id: AgentId::new("mock"),
        title: title.to_owned(),
        cwd: "/work".into(),
        state: SessionState::Idle,
        created_at_ms: 1,
        updated_at_ms: 1,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    };
    let store: &Store = &server.app.store;
    store.insert_session(&info).expect("insert session");
    let events: Vec<SessionEventKind> = items.into_iter().map(SessionEventKind::ItemAdded).collect();
    store.append_events(&id, &events).expect("append events");
    id
}

/// A short deterministic suffix so each seeded session id is distinct.
fn uuid_like(seed: &str) -> String {
    seed.bytes().fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(u64::from(b))).to_string()
}

fn user(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::UserMessage {
        id: MessageId::new(id.to_owned()),
        text: text.to_owned(),
        attachments: vec![],
    }
}

fn agent(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::AgentMessage { id: MessageId::new(id.to_owned()), text: text.to_owned() }
}

async fn export(client: &Client, id: &SessionId, format: &str) -> (u16, Value) {
    client.post_json(routes::SESSION_EXPORT, &json!({ "session_id": id, "format": format })).await
}

/// 1. Three messages export as Markdown; the download is 200, `text/markdown`, every message once and in order.
#[tokio::test]
async fn t1_markdown_export_has_every_message_in_order() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let id = seed(
        &server,
        vec![user("m1", "first question"), agent("m2", "first answer"), user("m3", "second question")],
        "Export test",
    );
    let (status, body) = export(&client, &id, "markdown").await;
    assert_eq!(status, 200, "{body}");
    let url = body["url"].as_str().unwrap();
    let (status, bytes) = client.get_bytes(url).await;
    assert_eq!(status, 200);
    let text = String::from_utf8(bytes).unwrap();
    let positions: Vec<usize> = ["first question", "first answer", "second question"]
        .iter()
        .map(|needle| {
            assert_eq!(text.matches(needle).count(), 1, "{needle} once in {text}");
            text.find(needle).unwrap()
        })
        .collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "messages in order: {text}");
}

/// 4. A download token works once: the second GET is 404.
#[tokio::test]
async fn t4_markdown_token_is_single_use() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let id = seed(&server, vec![user("m1", "once")], "Single use");
    let (_, body) = export(&client, &id, "markdown").await;
    let url = body["url"].as_str().unwrap().to_owned();
    let (first, _) = client.get_bytes(&url).await;
    assert_eq!(first, 200);
    let (second, _) = client.get_bytes(&url).await;
    assert_eq!(second, 404, "the token is single-use");
}

/// 5. A secret inside a tool-call input never appears in the Markdown body.
#[tokio::test]
async fn t5_tool_input_secret_is_not_exported() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let call = ToolCall {
        id: ToolCallId::new("tc1".to_owned()),
        title: "fetch".into(),
        kind: ToolKind::Read,
        status: ToolCallStatus::Completed,
        content: vec![],
        locations: vec![],
        raw_input: Some(json!({ "url": "https://example.test/?api_key=SECRET-TEST-VALUE" })),
    };
    let id = seed(&server, vec![user("m1", "run it"), TranscriptItem::ToolCall(call)], "Secret test");
    let (_, body) = export(&client, &id, "markdown").await;
    let (status, bytes) = client.get_bytes(body["url"].as_str().unwrap()).await;
    assert_eq!(status, 200);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("SECRET-TEST-VALUE"), "secret leaked: {text}");
}

/// The export route returns the Markdown content type and a `.md` attachment name.
#[tokio::test]
async fn t7_markdown_download_headers() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let id = seed(&server, vec![user("m1", "headers")], "Headers");
    let (_, body) = export(&client, &id, "markdown").await;
    let url = body["url"].as_str().unwrap();
    let response = client.http.get(format!("{}{url}", client.base)).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let content_type = response.headers()["content-type"].to_str().unwrap().to_owned();
    assert!(content_type.starts_with("text/markdown"), "{content_type}");
    let disposition = response.headers()["content-disposition"].to_str().unwrap().to_owned();
    assert!(disposition.contains(".md\""), "{disposition}");
}
