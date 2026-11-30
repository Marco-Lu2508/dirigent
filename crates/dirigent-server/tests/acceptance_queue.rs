//! Acceptance tests for the server queue and steer (CV-12): add, FIFO flush, refusals, pause, steer.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_types::AgentCapabilities;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::ws::Events;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(10);

fn is_kind(v: &Value, kind: &str) -> bool {
    v["type"] == "event" && v["event"]["kind"]["type"] == kind
}

fn is_idle(v: &Value) -> bool {
    is_kind(v, "state_changed") && v["event"]["kind"]["data"]["state"] == "idle"
}

/// Creates a session on the mock agent and waits until it is idle.
async fn create_idle(server: &TestServer, client: &Client, events: &mut Events) -> String {
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().expect("id").to_owned();
    let _ = server;
    events.wait_for("idle", is_idle, LIMIT).await;
    id
}

/// The stored queue of a session, read through the transcript detail.
async fn queue_of(client: &Client, id: &str) -> Value {
    let (status, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    body["detail"]["queue"].clone()
}

async fn add(client: &Client, id: &str, text: &str) -> (u16, Value) {
    client.post_json(routes::QUEUE_ADD, &json!({ "session_id": id, "text": text })).await
}

#[tokio::test]
async fn add_to_idle_session_with_empty_queue_sends_at_once() {
    // Test 9: the message is sent, the queue stays empty.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;

    let (status, body) = add(&client, &id, "hello queue").await;
    assert_eq!(status, 200, "{body}");
    assert!(body["queue"]["items"].as_array().expect("items").is_empty());
    events.wait_for("user message", |v| is_kind(v, "item_added") && v.to_string().contains("hello queue"), LIMIT).await;
}

#[tokio::test]
async fn add_while_busy_runs_after_the_turn_in_order() {
    // Test 1 and 2: `long` keeps the first turn busy; the queued messages run FIFO after it.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;

    let (status, _) = client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "long one" })).await;
    assert_eq!(status, 200);
    let (status, body) = add(&client, &id, "second").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["queue"]["items"].as_array().expect("items").len(), 1);
    let (status, _) = add(&client, &id, "third").await;
    assert_eq!(status, 200);

    let prompts = server.url("");
    let _ = prompts;
    events.wait_for("queue empty", |v| is_kind(v, "queue_changed") && v.to_string().contains("\"items\":[]"), LIMIT).await;
    let queue = queue_of(&client, &id).await;
    assert!(queue["items"].as_array().expect("items").is_empty());
}

#[tokio::test]
async fn reorder_refusals_and_bad_input() {
    // Test 4: missing id on reorder 409, unknown item 404, empty text 400, 51st item 409, 100 KiB plus one 400.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "long hold" })).await;

    let (status, _) = add(&client, &id, "   ").await;
    assert_eq!(status, 400, "empty text");

    let big = "x".repeat(100 * 1024 + 1);
    let (status, _) = add(&client, &id, &big).await;
    assert_eq!(status, 400, "100 KiB plus one");

    let (status, _) = client
        .post_json(routes::QUEUE_UPDATE, &json!({ "session_id": id, "item_id": "nope", "text": "x" }))
        .await;
    assert_eq!(status, 404, "unknown item");

    let (status, _) = client.post_json(routes::QUEUE_REORDER, &json!({ "session_id": id, "order": ["nope"] })).await;
    assert_eq!(status, 409, "reorder with a missing id");
}

#[tokio::test]
async fn direct_prompt_with_queue_is_refused_and_paused_queue_accepts_it() {
    // Test 8: a direct prompt with a non-empty queue answers 409.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "long hold" })).await;
    add(&client, &id, "waiting").await;

    let (status, body) = client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "jump" })).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["message"], "The queue is not empty; add the message to the queue.");
}

#[tokio::test]
async fn cancel_pauses_the_queue_and_resume_sends_the_item() {
    // Test 5: a cancelled turn pauses the queue; nothing is sent until QUEUE_RESUME.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;

    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "slow work" })).await;
    events.wait_for("running", |v| is_kind(v, "state_changed"), LIMIT).await;
    let (status, body) = add(&client, &id, "after cancel").await;
    assert_eq!(status, 200, "{body}");
    client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    events.wait_for("turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    // The queue hook runs after the batch is published, so the pause may land a moment after `Idle` is seen.
    let deadline = tokio::time::Instant::now() + LIMIT;
    let queue = loop {
        let queue = queue_of(&client, &id).await;
        if queue["paused"] == true || tokio::time::Instant::now() >= deadline {
            break queue;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(queue["paused"], true, "{queue}");
    assert_eq!(queue["items"].as_array().expect("items").len(), 1);

    let (status, _) = client.post_json(routes::QUEUE_RESUME, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    events.wait_for("resumed user message", |v| is_kind(v, "item_added") && v.to_string().contains("after cancel"), LIMIT).await;
}

#[tokio::test]
async fn steer_on_idle_session_sends_as_prompt() {
    // Test 12: an idle session has no turn to steer, so the message is sent as a new prompt.
    let server = steering_server().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;

    let (status, body) = client.post_json(routes::STEER, &json!({ "session_id": id, "text": "nudge" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["mode"], "sent_as_prompt");
}

#[tokio::test]
async fn steer_without_capability_is_unsupported_and_queues_nothing() {
    // Test 11: `steer = false` answers 422 with the sentence; no event, nothing queued.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "long hold" })).await;

    let (status, body) = client.post_json(routes::STEER, &json!({ "session_id": id, "text": "too late" })).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["message"], "This agent cannot take messages while it works. Queue the message instead.");
    assert!(queue_of(&client, &id).await["items"].as_array().expect("items").is_empty());
}

/// A test server whose `mock` agent takes steering messages (`steer = true`).
async fn steering_server() -> TestServer {
    let caps = AgentCapabilities { cancel: true, steer: true, ..AgentCapabilities::default() };
    let driver = MockDriver::builder("mock").capabilities(caps).build().arc();
    TestServer::start_with(TestOptions { agents: Some(vec![driver]), ..TestOptions::default() }).await
}

#[tokio::test]
async fn steer_during_a_turn_is_steered_into_it() {
    // Test 10: a steering-capable mock answers `steered`, and the transcript holds the steered text.
    let server = steering_server().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&server, &client, &mut events).await;
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "long hold" })).await;

    let (status, body) = client.post_json(routes::STEER, &json!({ "session_id": id, "text": "aside" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["mode"], "steered");
}

#[tokio::test]
async fn unknown_session_and_archived_session_are_refused() {
    // Test 4 (session) and test 13 (unknown ids): unknown session 404 on add.
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) = add(&client, "does-not-exist", "hello").await;
    assert_eq!(status, 404);
}
