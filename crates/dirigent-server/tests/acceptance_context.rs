//! Acceptance tests for CV-17: context usage, agent commands and the compaction route.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use futures::StreamExt;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const LIMIT: Duration = Duration::from_secs(10);

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens the event WebSocket with the client's session cookie, then reads hello.
async fn open_events(server: &TestServer, client: &Client) -> Ws {
    let mut request = server.ws_url().into_client_request().expect("request");
    request.headers_mut().insert("cookie", client.cookie.parse().expect("cookie header"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
    let hello = next_json(&mut ws).await;
    assert_eq!(hello["type"], "hello");
    ws
}

/// Reads the next text frame as JSON.
async fn next_json(ws: &mut Ws) -> Value {
    loop {
        if let Message::Text(text) = ws.next().await.expect("frame").expect("frame ok") {
            return serde_json::from_str(text.as_str()).expect("json");
        }
    }
}

/// Reads event frames until one has the given kind tag; returns it.
async fn wait_for_kind(ws: &mut Ws, tag: &str) -> Value {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "event" && msg["event"]["kind"]["type"] == tag {
            return msg;
        }
    }
}

/// Creates a session on the given agent and returns its id, after its startup events settled.
async fn create(client: &Client, agent: &str) -> String {
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": agent })).await;
    assert_eq!(status, 200);
    created["id"].as_str().expect("id").to_owned()
}

/// Test 2: a zero-usage report changes nothing stored and publishes nothing.
#[tokio::test]
async fn t02_zero_usage_is_dropped() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let id = create(&client, "mock").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "usage0" })).await;
        assert_eq!(status, 200);
        let _ = wait_for_kind(&mut ws, "state_changed").await;
        let (_, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert!(transcript["detail"]["usage"].is_null(), "zero usage must not be stored");
    })
    .await
    .expect("test timed out");
}

/// Test 5: no compaction command gives 422 `unsupported`; an unknown session gives 404.
#[tokio::test]
async fn t05_compact_without_command_is_unsupported() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create(&client, "mock").await;
        let (status, body) = client.post_json(routes::COMPACT_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 422, "body: {body}");
        assert_eq!(body["code"], "unsupported");

        let (status, _) = client
            .post_json(routes::COMPACT_SESSION, &json!({ "session_id": "00000000-0000-0000-0000-000000000000" }))
            .await;
        assert_eq!(status, 404);
    })
    .await
    .expect("test timed out");
}
