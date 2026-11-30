//! Acceptance tests 8-9: permission round trip and cancelling a slow turn.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use futures::StreamExt;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const LIMIT: Duration = Duration::from_secs(30);

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open_events(server: &TestServer, client: &Client) -> Ws {
    let mut request = server.ws_url().into_client_request().expect("request");
    request.headers_mut().insert("cookie", client.cookie.parse().expect("cookie header"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
    let hello = next_json(&mut ws).await;
    assert_eq!(hello["type"], "hello");
    ws
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        if let Message::Text(text) = ws.next().await.expect("frame").expect("frame ok") {
            return serde_json::from_str(text.as_str()).expect("json");
        }
    }
}

/// Reads event frames until one whose kind tag is `wanted` arrives, and returns it.
async fn wait_for_kind(ws: &mut Ws, wanted: &str) -> Value {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "event" && msg["event"]["kind"]["type"] == wanted {
            return msg;
        }
    }
}

/// Creates a session on the mock agent and returns its id.
async fn create(client: &Client) -> String {
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    created["id"].as_str().expect("id").to_owned()
}

/// Waits until the session reports Idle (the first turn-free state after start).
async fn wait_until_idle(ws: &mut Ws) {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "event"
            && msg["event"]["kind"]["type"] == "state_changed"
            && msg["event"]["kind"]["data"]["state"] == "idle"
        {
            return;
        }
    }
}

/// Test 8: a prompt containing "permission" raises a request, the answer resolves it and the turn finishes.
#[tokio::test]
async fn t08_permission_round_trip() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let session_id = create(&client).await;
        wait_until_idle(&mut ws).await;

        let (status, _) = client
            .post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "please ask permission" }))
            .await;
        assert_eq!(status, 200);

        let request = loop {
            let msg = wait_for_kind(&mut ws, "item_added").await;
            if msg["event"]["kind"]["data"]["type"] == "permission_request" {
                break msg;
            }
        };
        let request_id = request["event"]["kind"]["data"]["id"].as_str().expect("permission id").to_owned();

        let (status, _) = client
            .post_json(
                routes::ANSWER_PERMISSION,
                &json!({ "session_id": session_id, "request_id": request_id, "option_id": "allow" }),
            )
            .await;
        assert_eq!(status, 200);

        let resolved = wait_for_kind(&mut ws, "permission_resolved").await;
        assert_eq!(resolved["event"]["kind"]["data"]["resolution"]["option_id"], "allow");
        let ended = wait_for_kind(&mut ws, "turn_ended").await;
        assert_eq!(ended["event"]["kind"]["data"]["stop_reason"], "end_turn");
    })
    .await
    .expect("timeout");
}

/// Review finding 3: an agent whose event stream vanishes mid-turn ends the session `failed`, over the WebSocket and in
/// the session list.
#[tokio::test]
async fn t14_vanished_agent_ends_failed() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let session_id = create(&client).await;
        wait_until_idle(&mut ws).await;

        let (status, _) = client
            .post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "vanish now" }))
            .await;
        assert_eq!(status, 200);
        let failed = loop {
            let msg = wait_for_kind(&mut ws, "state_changed").await;
            if msg["event"]["kind"]["data"]["state"] == "failed" {
                break msg;
            }
        };
        assert_eq!(failed["event"]["kind"]["data"]["reason"], "agent stopped unexpectedly");

        let (status, body) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        assert_eq!(status, 200);
        let session = body["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|s| s["id"] == session_id.as_str())
            .expect("session is listed");
        assert_eq!(session["state"]["state"], "failed");
        assert_eq!(session["state"]["reason"], "agent stopped unexpectedly");
    })
    .await
    .expect("timeout");
}

#[tokio::test]
async fn t09_cancel_ends_slow_turn() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let session_id = create(&client).await;
        wait_until_idle(&mut ws).await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "slow work" })).await;
        assert_eq!(status, 200);
        let _running = wait_for_kind(&mut ws, "state_changed").await;

        let (status, _) = client.post_json(routes::CANCEL, &json!({ "session_id": session_id })).await;
        assert_eq!(status, 200);
        let ended = wait_for_kind(&mut ws, "turn_ended").await;
        assert_eq!(ended["event"]["kind"]["data"]["stop_reason"], "cancelled");
    })
    .await
    .expect("timeout");
}
