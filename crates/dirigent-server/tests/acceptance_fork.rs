//! Acceptance tests for CV-26: server-side fork and rewind.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::{ATTACHMENT_FILENAME_HEADER, routes};
use dirigent_store::Store;
use dirigent_types::{AgentCapabilities, SessionId};
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::ws::Events;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(30);
/// A 1x1 PNG image, as hex.
const PNG_HEX: &str = "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360f8cfc0f01f0005000201a37d80370000000049454e44ae426082";

/// The bytes of the 1x1 PNG.
fn png() -> Vec<u8> {
    (0..PNG_HEX.len()).step_by(2).map(|i| u8::from_str_radix(&PNG_HEX[i..i + 2], 16).expect("hex")).collect()
}

/// A mock agent that accepts images in prompts.
fn image_driver() -> MockDriver {
    MockDriver::builder("mock")
        .capabilities(AgentCapabilities { image_prompts: true, cancel: true, ..AgentCapabilities::default() })
        .build()
}

/// Uploads the PNG and answers its attachment id.
async fn upload_png(client: &Client) -> String {
    let (status, raw) =
        client.post_bytes(routes::ATTACHMENT_UPLOAD, &[(ATTACHMENT_FILENAME_HEADER, "dot.png")], png()).await;
    assert_eq!(status, 200);
    serde_json::from_slice::<Value>(&raw).expect("meta")["id"].as_str().expect("id").to_owned()
}

fn is_idle(msg: &Value) -> bool {
    msg["type"] == "event"
        && msg["event"]["kind"]["type"] == "state_changed"
        && msg["event"]["kind"]["data"]["state"] == "idle"
}

/// Creates a mock session and waits until it is idle. The returned event stream stays open for the test.
async fn start_session(server: &TestServer, client: &Client) -> (Events, String) {
    let mut events = Events::open(server, None).await;
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().expect("id").to_owned();
    events.wait_for("idle", is_idle, LIMIT).await;
    (events, id)
}

/// Sends one prompt and waits until its turn has ended.
async fn prompt_and_wait(events: &mut Events, client: &Client, id: &str, text: &str) {
    let (status, _) =
        client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text, "attachments": [] })).await;
    assert_eq!(status, 200, "prompt accepted");
    events.wait_for("idle", is_idle, LIMIT).await;
}

async fn items(client: &Client, id: &str) -> Vec<Value> {
    let (status, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    body["items"].as_array().expect("items").clone()
}

/// The transcript item types in order. Turn ends are included: a fork keeps the `TurnEnded` of every turn it copies.
fn kinds_of(items: &[Value]) -> Vec<String> {
    items.iter().map(|i| i["type"].as_str().expect("type").to_owned()).collect()
}

/// Id of the nth item of the given transcript type (`user_message` or `agent_message`).
fn nth_id(items: &[Value], kind: &str, nth: usize) -> String {
    items.iter().filter(|item| item["type"] == kind).nth(nth).expect("item of that kind")["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

async fn fork(client: &Client, source: &str, anchor: Value) -> (u16, Value) {
    client.post_json(routes::FORK_SESSION, &json!({ "session_id": source, "anchor": anchor })).await
}

/// Test 1: fork after the first reply keeps turn one, adds the notice, and leaves the source as it was.
#[tokio::test]
async fn t01_fork_after_reply_copies_turn_one_and_notice() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    prompt_and_wait(&mut events, &client, &source, "two").await;
    let before = items(&client, &source).await;
    let reply = nth_id(&before, "agent_message", 0);

    let (status, body) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("fork id").to_owned();
    assert_eq!(body["session"]["forked_from"]["session_id"], source);
    assert_eq!(body["session"]["forked_from"]["anchor"], reply);
    assert_eq!(body["session"]["forked_from"]["kind"], "after_reply");

    let forked = items(&client, &fork_id).await;
    assert_eq!(
        kinds_of(&forked),
        ["user_message", "agent_message", "turn_ended", "notice"],
        "turn one plus the notice"
    );
    let notice = forked.iter().rev().find(|i| i["type"] == "notice").expect("notice");
    assert!(notice["text"].as_str().expect("text").starts_with("Forked from "));
    assert_eq!(items(&client, &source).await, before, "the source transcript is unchanged");
}

/// Test 1 (second half): the Created event reaches a WebSocket client within one second.
#[tokio::test]
async fn t01_created_event_is_published_at_once() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    let reply = nth_id(&items(&client, &source).await, "agent_message", 0);
    let (status, _) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200);
    events.wait_for("created", |m| m["event"]["kind"]["type"] == "created", Duration::from_secs(1)).await;
}

/// Test 2: forking before the second user message keeps turn one and prefills the second message's text.
#[tokio::test]
async fn t02_before_second_message_prefills_and_keeps_turn_one() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    prompt_and_wait(&mut events, &client, &source, "two").await;
    let second = nth_id(&items(&client, &source).await, "user_message", 1);

    let (status, body) =
        fork(&client, &source, json!({ "kind": "before_message", "message_id": second })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["prefill"], "two");
    assert_eq!(body["session"]["forked_from"]["kind"], "before_message");
    let fork_id = body["session"]["id"].as_str().expect("fork id").to_owned();
    assert_eq!(
        kinds_of(&items(&client, &fork_id).await),
        ["user_message", "agent_message", "turn_ended", "notice"]
    );
}

/// Test 2 (second half): forking before the first message gives an empty history and the first message as prefill.
#[tokio::test]
async fn t02_before_first_message_has_empty_history() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    let first = nth_id(&items(&client, &source).await, "user_message", 0);

    let (status, body) =
        fork(&client, &source, json!({ "kind": "before_message", "message_id": first })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["prefill"], "one");
    let fork_id = body["session"]["id"].as_str().expect("fork id").to_owned();
    let forked = items(&client, &fork_id).await;
    assert_eq!(forked.len(), 1, "only the notice remains");
    assert_eq!(forked[0]["type"], "notice");
}

/// Test 3: refusals. Unknown anchor 404, user message for AfterReply 400, agent message for BeforeMessage 400.
#[tokio::test]
async fn t03_refusals_use_the_documented_statuses() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    let all = items(&client, &source).await;
    let user = nth_id(&all, "user_message", 0);
    let agent = nth_id(&all, "agent_message", 0);

    let (s, _) =
        fork(&client, &source, json!({ "kind": "after_reply", "message_id": "no-such-message" })).await;
    assert_eq!(s, 404, "unknown anchor");
    let (s, _) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": user })).await;
    assert_eq!(s, 400, "user message for AfterReply");
    let (s, _) = fork(&client, &source, json!({ "kind": "before_message", "message_id": agent })).await;
    assert_eq!(s, 400, "agent message for BeforeMessage");
}

/// Test 4: the first prompt of a fork carries the replay as context; the transcript keeps only the typed text; the
/// second prompt carries none.
#[tokio::test]
async fn t04_first_prompt_carries_context_second_does_not() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    let reply = nth_id(&items(&client, &source).await, "agent_message", 0);
    let (status, body) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("fork id").to_owned();
    events.wait_for("fork idle", |m| is_idle(m) && m["event"]["session_id"] == fork_id, LIMIT).await;

    prompt_and_wait(&mut events, &client, &fork_id, "echo").await;
    let first = items(&client, &fork_id).await;
    // The copied turn one has its own user message; the typed prompt is the last one.
    let user = first.iter().rev().find(|i| i["type"] == "user_message").expect("user message");
    assert_eq!(user["text"], "echo", "the transcript holds only the typed text");
    let reply_text =
        first.iter().rev().find(|i| i["type"] == "agent_message").expect("reply")["text"].clone();
    assert!(
        !reply_text.as_str().unwrap().contains("context=none"),
        "first prompt carries context: {reply_text}"
    );
    assert!(reply_text.as_str().unwrap().contains("context="), "{reply_text}");

    prompt_and_wait(&mut events, &client, &fork_id, "echo").await;
    let second = items(&client, &fork_id).await;
    let last = second.iter().rev().find(|i| i["type"] == "agent_message").expect("reply")["text"].clone();
    assert!(last.as_str().unwrap().contains("context=none"), "second prompt has no context: {last}");
}

/// Test 7: a fork of a fork points at its direct parent.
#[tokio::test]
async fn t07_fork_of_a_fork_points_at_its_parent() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    let reply = nth_id(&items(&client, &source).await, "agent_message", 0);
    let (_, first) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    let first_id = first["session"]["id"].as_str().expect("id").to_owned();
    let inner_reply = nth_id(&items(&client, &first_id).await, "agent_message", 0);
    let (status, second) =
        fork(&client, &first_id, json!({ "kind": "after_reply", "message_id": inner_reply })).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["session"]["forked_from"]["session_id"], first_id);
}

/// Test 5: with a cap of 1000 characters, long messages are cut to the cap plus the marker; the newest turn survives and
/// the marker names the omitted count.
#[tokio::test]
async fn t05_replay_cap_keeps_newest_turns_and_names_the_omitted_count() {
    let driver = MockDriver::new("mock", true);
    let prompts = driver.prompts();
    let server = TestServer::start_with(TestOptions {
        agents: Some(vec![driver.arc()]),
        settings: Some(json!({ "conversation": { "fork_replay_max_chars": 1000 } })),
        ..TestOptions::default()
    })
    .await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    let long = "x".repeat(400);
    for n in 0..4 {
        prompt_and_wait(&mut events, &client, &source, &format!("{n}-{long}")).await;
    }
    let reply = nth_id(&items(&client, &source).await, "agent_message", 3);
    let (status, body) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("id").to_owned();
    events.wait_for("fork idle", |m| is_idle(m) && m["event"]["session_id"] == fork_id, LIMIT).await;

    prompt_and_wait(&mut events, &client, &fork_id, "echo").await;
    let context = prompts.snapshot().last().expect("a prompt").context.clone().expect("context");
    assert!(context.len() <= 1000 + 64, "cap plus marker: {}", context.len());
    assert!(context.contains("[... "), "a marker names the omitted turns: {context}");
    assert!(context.contains(" earlier turns omitted ..."), "{context}");
    assert!(context.contains("3-xxxx"), "the newest turn survives: {context}");
    assert!(!context.contains("0-xxxx"), "the oldest turn is dropped");
}

/// Test 6: the replay names an image by placeholder, never its bytes; after deleting the source the fork's image still
/// downloads.
#[tokio::test]
async fn t06_attachment_is_a_placeholder_and_survives_deleting_the_source() {
    let driver = image_driver();
    let prompts = driver.prompts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    let attachment = upload_png(&client).await;
    let (status, _) = client
        .post_json(
            routes::PROMPT,
            &json!({ "session_id": source, "text": "look", "attachments": [attachment] }),
        )
        .await;
    assert_eq!(status, 200);
    events.wait_for("turn one ended", is_idle, LIMIT).await;
    let reply = nth_id(&items(&client, &source).await, "agent_message", 0);
    let (status, body) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("id").to_owned();
    events.wait_for("fork idle", |m| is_idle(m) && m["event"]["session_id"] == fork_id, LIMIT).await;

    prompt_and_wait(&mut events, &client, &fork_id, "echo").await;
    let context = prompts.snapshot().last().expect("a prompt").context.clone().expect("context");
    assert!(context.contains("[attachment: dot.png (image/png, "), "placeholder: {context}");
    assert!(!context.contains("PNG"), "no bytes in the replay");

    let (status, _) = client.post_json(routes::DELETE_SESSION, &json!({ "session_id": source })).await;
    assert_eq!(status, 200);
    let (status, bytes) = client.get_bytes(&routes::ATTACHMENT_GET.replace("{id}", &attachment)).await;
    assert_eq!(status, 200, "the fork's image still downloads");
    assert_eq!(bytes, png());
}

/// Test 8: the pending context survives a restart. After the restart the fork resumes lazily on its first prompt; that
/// prompt carries the context exactly once, and a refused prompt (422, image without image support) leaves it pending.
#[tokio::test]
async fn t08_pending_context_survives_restart_and_is_delivered_once() {
    let driver = MockDriver::new("mock", true);
    let prompts = driver.prompts();
    let server = TestServer::start_with(TestOptions {
        agents: Some(vec![driver.clone().arc()]),
        ..TestOptions::default()
    })
    .await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "one").await;
    let reply = nth_id(&items(&client, &source).await, "agent_message", 0);
    let (status, body) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("id").to_owned();
    let id = SessionId::new(fork_id.clone());
    events.wait_for("fork idle", |m| is_idle(m) && m["event"]["session_id"] == fork_id, LIMIT).await;
    assert!(pending(&server.data_dir, &id).is_some(), "stored after creation");

    let dir = server.shutdown();
    let restarted = TestServer::start_with(TestOptions {
        agents: Some(vec![driver.clone().arc()]),
        data_dir: Some(dir),
        ..TestOptions::default()
    })
    .await;
    assert!(pending(&restarted.data_dir, &id).is_some(), "still there after a restart");

    // Restart: the fork is not live; the first prompt resumes it lazily. A refused prompt keeps the context pending.
    let client = Client::pair(&restarted).await;
    let mut events = Events::open(&restarted, None).await;
    let image = upload_png(&client).await;
    let (status, _) = client
        .post_status(routes::PROMPT, &json!({ "session_id": fork_id, "text": "pic", "attachments": [image] }))
        .await;
    assert_eq!(status.as_u16(), 422, "an image for an agent without image support");
    assert!(pending(&restarted.data_dir, &id).is_some(), "a refused prompt keeps the context pending");

    // The first accepted prompt delivers the context once; the next prompt carries none.
    prompt_and_wait(&mut events, &client, &fork_id, "echo").await;
    let sent = prompts.snapshot();
    let with_context: Vec<_> = sent.iter().filter(|p| p.context.is_some()).collect();
    assert_eq!(with_context.len(), 1, "the context reaches the agent exactly once");
    assert!(pending(&restarted.data_dir, &id).is_none(), "cleared after delivery");
    prompt_and_wait(&mut events, &client, &fork_id, "echo").await;
    let sent = prompts.snapshot();
    assert_eq!(
        sent.iter().filter(|p| p.context.is_some()).count(),
        1,
        "the second prompt carries no context"
    );
}

/// The pending fork context a session has in the store, read straight from the data directory.
fn pending(data_dir: &std::path::Path, id: &SessionId) -> Option<String> {
    Store::open(&data_dir.join("dirigent.sqlite3")).expect("store").pending_context(id).expect("read")
}

/// The stored queue of a session, read straight from the data directory.
fn stored_queue(data_dir: &std::path::Path, id: &str) -> dirigent_types::QueueState {
    Store::open(&data_dir.join("dirigent.sqlite3"))
        .expect("store")
        .queue_load(&SessionId::new(id.to_owned()))
        .expect("queue")
}

/// Test 9: queued messages stay with their session. The source keeps both; the fork starts with an empty queue that is
/// not paused. Usage is not copied either.
#[tokio::test]
async fn t09_fork_starts_with_no_queue_and_the_source_keeps_its_own() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (mut events, source) = start_session(&server, &client).await;
    prompt_and_wait(&mut events, &client, &source, "usage one").await;
    let reply = nth_id(&items(&client, &source).await, "agent_message", 0);

    // A slow turn with two queued messages; the cancel pauses the queue and keeps both messages in it.
    let (status, _) = client
        .post_json(routes::PROMPT, &json!({ "session_id": source, "text": "slow hold", "attachments": [] }))
        .await;
    assert_eq!(status, 200);
    for text in ["queued a", "queued b"] {
        let (status, body) =
            client.post_json(routes::QUEUE_ADD, &json!({ "session_id": source, "text": text })).await;
        assert_eq!(status, 200, "{body}");
    }
    client.post_json(routes::CANCEL, &json!({ "session_id": source })).await;
    let deadline = tokio::time::Instant::now() + LIMIT;
    while !(stored_queue(&server.data_dir, &source).paused
        && stored_queue(&server.data_dir, &source).items.len() == 2)
    {
        assert!(tokio::time::Instant::now() < deadline, "the source queue pauses with both messages");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (status, body) = fork(&client, &source, json!({ "kind": "after_reply", "message_id": reply })).await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("id").to_owned();
    let fork_queue = stored_queue(&server.data_dir, &fork_id);
    assert!(fork_queue.items.is_empty(), "the fork has no queued messages");
    assert!(!fork_queue.paused, "the fork's queue is not paused");
    assert_eq!(stored_queue(&server.data_dir, &source).items.len(), 2, "the source keeps both messages");

    let (_, fork_detail) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": fork_id })).await;
    assert!(fork_detail["detail"]["usage"].is_null(), "usage is not copied");
}
