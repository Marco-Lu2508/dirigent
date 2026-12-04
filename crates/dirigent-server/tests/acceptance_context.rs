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

/// Reads frames until the session reports `idle`; returns that frame.
async fn wait_for_idle(ws: &mut Ws) -> Value {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "event"
            && msg["event"]["kind"]["type"] == "state_changed"
            && msg["event"]["kind"]["data"]["state"] == "idle"
        {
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
        let _ = wait_for_idle(&mut ws).await;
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
            .post_json(
                routes::COMPACT_SESSION,
                &json!({ "session_id": "00000000-0000-0000-0000-000000000000" }),
            )
            .await;
        assert_eq!(status, 404);
    })
    .await
    .expect("test timed out");
}

/// Reads the stored transcript of a session through the HTTP route.
async fn transcript(client: &Client, id: &str) -> Value {
    let (status, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "body: {body}");
    body
}

/// Test 1: `UsageUpdated` is broadcast, stays out of the event log, is stored in the detail and survives a restart.
#[tokio::test]
async fn t01_usage_is_broadcast_and_persisted() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let id = create(&client, "mock").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "usage" })).await;
        assert_eq!(status, 200);
        let frame = wait_for_kind(&mut ws, "usage_updated").await;
        assert_eq!(frame["event"]["kind"]["data"]["used"], 4200);
        assert_eq!(frame["event"]["kind"]["data"]["size"], 10000);
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let body = transcript(&client, &id).await;
        assert_eq!(body["detail"]["usage"]["used"], 4200);
        assert_eq!(body["detail"]["usage"]["size"], 10000);

        let dir = server.shutdown();
        let restarted = TestServer::start_on(Some(dir)).await;
        let client = Client::pair(&restarted).await;
        let body = transcript(&client, &id).await;
        assert_eq!(body["detail"]["usage"]["used"], 4200, "usage must survive a restart");
        assert_eq!(body["detail"]["usage"]["size"], 10000);
    })
    .await
    .expect("test timed out");
}

/// Test 3: `commands` stores the command list; a second `CommandsChanged` replaces it.
#[tokio::test]
async fn t03_commands_are_stored_and_replaced() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let id = create(&client, "mock").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "commands" })).await;
        assert_eq!(status, 200);
        let _ = wait_for_kind(&mut ws, "commands_changed").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;
        let body = transcript(&client, &id).await;
        let names: Vec<&str> = body["detail"]["commands"]
            .as_array()
            .expect("commands")
            .iter()
            .map(|c| c["name"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(names, ["compact", "review"]);
    })
    .await
    .expect("test timed out");
}

/// Test 4: `/compact` after `commands` shows the user message `/compact`, a completed Compaction with `mock summary`
/// and usage 800 of 10000.
#[tokio::test]
async fn t04_compact_runs_the_compaction_command() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let id = create(&client, "mock").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "commands" })).await;
        assert_eq!(status, 200);
        let _ = wait_for_kind(&mut ws, "commands_changed").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, body) = client.post_json(routes::COMPACT_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200, "body: {body}");
        // The compaction turn starts with a `Running` state change; its usage and summary come before the `Idle`.
        let _ = wait_for_idle(&mut ws).await;

        let body = transcript(&client, &id).await;
        let items = body["items"].as_array().expect("items");
        let text = serde_json::to_string(items).expect("json");
        assert!(text.contains("/compact"), "the compact prompt is a user message: {text}");
        assert!(text.contains("mock summary"), "the completed compaction has the summary: {text}");
        assert_eq!(body["detail"]["usage"]["used"], 800);
        assert_eq!(body["detail"]["usage"]["size"], 10000);
    })
    .await
    .expect("test timed out");
}

/// Test 5, busy part: a compaction request while a turn runs gets 409 and the session is left alone.
#[tokio::test]
async fn t05_compact_while_busy_is_conflict() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let id = create(&client, "mock").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "commands" })).await;
        assert_eq!(status, 200);
        let _ = wait_for_kind(&mut ws, "commands_changed").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "slow" })).await;
        assert_eq!(status, 200);
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, body) = client.post_json(routes::COMPACT_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 409, "body: {body}");
        assert_eq!(body["message"], "Wait for the current turn to finish.");
        let _ = client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    })
    .await
    .expect("test timed out");
}

/// The agent binding reported by a turn (`bound`) is stored in the session row and survives a restart.
#[tokio::test]
async fn t06_agent_binding_is_stored_and_survives_restart() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let id = create(&client, "mock").await;
        let _ = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "bound" })).await;
        assert_eq!(status, 200);
        let _ = wait_for_kind(&mut ws, "agent_bound").await;
        let _ = wait_for_idle(&mut ws).await;
        // The usage hook stores the binding after the batch is published. The transcript route answers only once the
        // hooks of the last batch have run, so reading it first makes the store read below deterministic.
        let _ = transcript(&client, &id).await;

        let store = dirigent_store::Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("open");
        let sid = dirigent_types::SessionId::new(id.clone());
        let binding = store.agent_binding(&sid).expect("read").expect("binding stored");
        assert_eq!(binding.agent_session_id, "bound-1");
        drop(store);

        let dir = server.shutdown();
        let restarted = TestServer::start_on(Some(dir)).await;
        let store = dirigent_store::Store::open(&restarted.data_dir.join("dirigent.sqlite3")).expect("open");
        let binding = store.agent_binding(&sid).expect("read").expect("binding survives restart");
        assert_eq!(binding.agent_session_id, "bound-1");
    })
    .await
    .expect("test timed out");
}
