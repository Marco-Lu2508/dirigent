//! Acceptance tests 6-7: session creation events and prompt streaming with the transcript.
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

/// Opens the event WebSocket with the client's session cookie and an Origin matching the server, then reads hello.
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

/// Reads frames until `count` event messages were seen, skipping the auto-title, capabilities and activity events
/// that other tasks own; returns the remaining event frames.
async fn collect_turn_events(ws: &mut Ws, count: usize) -> Vec<Value> {
    let mut out = Vec::new();
    while out.len() < count {
        let msg = next_json(ws).await;
        if msg["type"] == "event"
            && !matches!(kind(&msg), "title_changed" | "capabilities_changed" | "activity_changed")
        {
            out.push(msg);
        }
    }
    out
}

/// Kind tag of an event frame.
fn kind(frame: &Value) -> &str {
    frame["event"]["kind"]["type"].as_str().unwrap_or_default()
}

/// Test 6: creating a session publishes Created, StateChanged(Starting) and StateChanged(Idle) over the WebSocket with
/// consecutive sequence numbers.
#[tokio::test]
async fn t06_create_publishes_lifecycle_in_order() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let (status, _) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
        assert_eq!(status, 200);
        let events = collect_turn_events(&mut ws, 3).await;
        assert_eq!(kind(&events[0]), "created");
        assert_eq!(kind(&events[1]), "state_changed");
        assert_eq!(events[1]["event"]["kind"]["data"]["state"], "starting");
        assert_eq!(kind(&events[2]), "state_changed");
        assert_eq!(events[2]["event"]["kind"]["data"]["state"], "idle");
        let seqs: Vec<u64> = events.iter().map(|e| e["seq"].as_u64().expect("seq")).collect();
        // A filtered capabilities event takes a sequence number between starting and idle, so the numbers increase.
        assert!(seqs[1] > seqs[0], "sequence numbers increase");
        assert!(seqs[2] > seqs[1], "sequence numbers increase");
    })
    .await
    .expect("timeout");
}

/// Test 7: a prompt streams UserMessage, Running, chunks, TurnEnded and Idle; the transcript folds them and carries
/// event_seq; a second prompt during a turn answers 409.
#[tokio::test]
async fn t07_prompt_streams_and_transcript_matches() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = open_events(&server, &client).await;
        let (_, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
        let session_id = created["id"].as_str().expect("id").to_owned();
        let _ = collect_turn_events(&mut ws, 3).await;

        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "hello" })).await;
        assert_eq!(status, 200);
        // user message item, Running, two chunks, TurnEnded, Idle
        let events = collect_turn_events(&mut ws, 6).await;
        let kinds: Vec<&str> = events.iter().map(kind).collect();
        assert_eq!(
            kinds,
            vec![
                "item_added",
                "state_changed",
                "agent_message_chunk",
                "agent_message_chunk",
                "turn_ended",
                "state_changed"
            ]
        );
        assert_eq!(events[1]["event"]["kind"]["data"]["state"], "running");

        let (status, transcript) =
            client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": session_id })).await;
        assert_eq!(status, 200);
        let last_seq = events.last().and_then(|e| e["seq"].as_u64()).expect("seq");
        assert!(transcript["event_seq"].as_u64().expect("event_seq") >= last_seq);
        let items = transcript["items"].as_array().expect("items");
        assert!(items.iter().any(|i| i["type"] == "user_message" && i["text"] == "hello"));
        assert!(items.iter().any(|i| i["type"] == "agent_message" && i["text"] == "Hello world"));
        assert!(items.iter().any(|i| i["type"] == "turn_ended"));

        // Test 7 (review finding 1): a second prompt while a turn runs answers 409 with code `conflict`.
        let (status, _) = client
            .post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "slow again" }))
            .await;
        assert_eq!(status, 200);
        let (status, body) =
            client.post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "second" })).await;
        assert_eq!(status, 409, "a second prompt while a turn runs must answer 409");
        assert_eq!(body["code"], "conflict");
        let (status, _) = client.post_json(routes::CANCEL, &json!({ "session_id": session_id })).await;
        assert_eq!(status, 200);
    })
    .await
    .expect("timeout");
}
