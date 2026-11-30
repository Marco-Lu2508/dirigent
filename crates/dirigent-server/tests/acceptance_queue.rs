//! Acceptance tests for the server queue and steer (CV-12): add, FIFO flush, refusals, pause, restart, steer, auth.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::doc_markdown,
    clippy::needless_continue,
    clippy::assert_is_empty
)]
mod support;

use std::time::Duration;

use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_store::AttachmentRecord;
use dirigent_store::Store;
use dirigent_types::{
    AgentCapabilities, AttachmentId, AttachmentKind, AttachmentMeta, PromptInput, QueueState, SessionId,
};
use serde_json::{Value, json};
use support::mock::{MockDriver, Recorder};
use support::ws::Events;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(10);

fn is_kind(v: &Value, kind: &str) -> bool {
    v["type"] == "event" && v["event"]["kind"]["type"] == kind
}

fn is_idle(v: &Value) -> bool {
    is_state(v, "idle")
}

fn is_state(v: &Value, state: &str) -> bool {
    is_kind(v, "state_changed") && v["event"]["kind"]["data"]["state"] == state
}

/// A `QueueChanged` event with no items left.
fn is_queue_empty(v: &Value) -> bool {
    is_kind(v, "queue_changed") && v["event"]["kind"]["data"]["items"].as_array().is_some_and(Vec::is_empty)
}

fn is_user_message(v: &Value, text: &str) -> bool {
    is_kind(v, "item_added") && v["event"]["kind"]["data"]["text"] == text
}

/// A started server whose `mock` agent records prompts; `steer` sets its steering capability.
async fn recording_server(steer: bool, settings: Option<Value>) -> (TestServer, Recorder<PromptInput>) {
    let caps = AgentCapabilities { cancel: true, steer, ..AgentCapabilities::default() };
    let driver = MockDriver::builder("mock").capabilities(caps).build();
    let prompts = driver.prompts();
    let options = TestOptions { agents: Some(vec![driver.arc()]), settings, ..TestOptions::default() };
    (TestServer::start_with(options).await, prompts)
}

/// Creates a session on the mock agent and waits until it is idle.
async fn create_idle(client: &Client, events: &mut Events) -> String {
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().expect("id").to_owned();
    events.wait_for("idle", is_idle, LIMIT).await;
    id
}

/// A second handle on the server's database. The transcript route does not report the queue until CV-08 wires
/// `get_detail` into it, so the tests read the queue from the store.
fn store_of(server: &TestServer) -> Store {
    Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("open store")
}

fn stored_queue(server: &TestServer, id: &str) -> QueueState {
    store_of(server).queue_load(&SessionId::new(id.to_owned())).expect("queue")
}

/// Polls the stored queue until `done` holds, then returns it.
async fn queue_where(server: &TestServer, id: &str, done: impl Fn(&QueueState) -> bool) -> QueueState {
    let deadline = tokio::time::Instant::now() + LIMIT;
    loop {
        let queue = stored_queue(server, id);
        if done(&queue) || tokio::time::Instant::now() >= deadline {
            return queue;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn add(client: &Client, id: &str, text: &str) -> (u16, Value) {
    client.post_json(routes::QUEUE_ADD, &json!({ "session_id": id, "text": text })).await
}

async fn prompt(client: &Client, id: &str, text: &str) -> (u16, Value) {
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text })).await
}

fn texts(prompts: &Recorder<PromptInput>) -> Vec<String> {
    prompts.snapshot().into_iter().map(|p| p.text).collect()
}

/// Waits until the agent has been sent `count` prompts.
async fn wait_prompts(prompts: &Recorder<PromptInput>, count: usize) {
    let deadline = tokio::time::Instant::now() + LIMIT;
    while prompts.snapshot().len() < count && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn item_ids(body: &Value) -> Vec<String> {
    body["queue"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| i["id"].as_str().expect("item id").to_owned())
        .collect()
}

#[tokio::test]
async fn add_to_idle_session_with_empty_queue_sends_at_once() {
    // Test 9: the message is sent, the queue stays empty.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;

    let (status, body) = add(&client, &id, "hello queue").await;
    assert_eq!(status, 200, "{body}");
    assert!(item_ids(&body).is_empty());
    events.wait_for("user message", |v| is_user_message(v, "hello queue"), LIMIT).await;
    assert_eq!(texts(&prompts), ["hello queue"]);
}

#[tokio::test]
async fn queued_messages_run_in_fifo_order_after_the_turn() {
    // Tests 1 and 2: `long` keeps the first turn busy; the queued messages run FIFO after it.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;

    assert_eq!(prompt(&client, &id, "long one").await.0, 200);
    let (status, body) = add(&client, &id, "second").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(item_ids(&body).len(), 1);
    events.wait_for("QueueChanged with one item", |v| is_kind(v, "queue_changed"), LIMIT).await;
    assert_eq!(add(&client, &id, "third").await.0, 200);

    events.wait_for("first turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("second user message", |v| is_user_message(v, "second"), LIMIT).await;
    // The queue empties when `third` is taken off it, which can be published before or after its user message.
    let (third_seen, empty_seen) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
    events
        .wait_for(
            "third user message and an emptied queue",
            |v| {
                third_seen.set(third_seen.get() || is_user_message(v, "third"));
                empty_seen.set(empty_seen.get() || is_queue_empty(v));
                third_seen.get() && empty_seen.get()
            },
            LIMIT,
        )
        .await;
    assert_eq!(texts(&prompts), ["long one", "second", "third"]);
    assert!(stored_queue(&server, &id).items.is_empty());

    let (_, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    let order: Vec<&str> = transcript["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|i| i["type"] == "user_message")
        .map(|i| i["text"].as_str().expect("text"))
        .collect();
    assert_eq!(order, ["long one", "second", "third"]);
}

#[tokio::test]
async fn reorder_update_and_remove_apply_before_the_flush() {
    // Test 3: reorder (c, a, b), update b, remove a: the flush runs c, then b with its new text.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    // `slow` holds the turn for as long as the edits take; the cancel then pauses and RESUME starts the flush.
    prompt(&client, &id, "slow hold").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    add(&client, &id, "a").await;
    add(&client, &id, "b").await;
    let (_, body) = add(&client, &id, "c").await;
    let ids = item_ids(&body);
    assert_eq!(ids.len(), 3);

    let order = json!([ids[2], ids[0], ids[1]]);
    let (status, body) =
        client.post_json(routes::QUEUE_REORDER, &json!({ "session_id": id, "order": order })).await;
    assert_eq!(status, 200, "{body}");
    let update = json!({ "session_id": id, "item_id": ids[1], "text": "b changed" });
    assert_eq!(client.post_json(routes::QUEUE_UPDATE, &update).await.0, 200);
    let remove = json!({ "session_id": id, "item_id": ids[0] });
    let (status, body) = client.post_json(routes::QUEUE_REMOVE, &remove).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(item_ids(&body), [ids[2].clone(), ids[1].clone()]);

    client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    queue_where(&server, &id, |q| q.paused).await;
    client.post_json(routes::QUEUE_RESUME, &json!({ "session_id": id })).await;
    events.wait_for("queue emptied", is_queue_empty, LIMIT).await;
    wait_prompts(&prompts, 3).await;
    assert_eq!(texts(&prompts), ["slow hold", "c", "b changed"]);
}

#[tokio::test]
async fn refusals_and_bad_input() {
    // Test 4: reorder with a missing id 409, unknown item 404, empty text 400, 51st item 409, 100 KiB plus one 400,
    // archived session 409.
    let (server, _prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "slow hold").await;

    assert_eq!(add(&client, &id, "   ").await.0, 400, "empty text");
    assert_eq!(add(&client, &id, &"x".repeat(100 * 1024 + 1)).await.0, 400, "100 KiB plus one");
    let (status, body) = add(&client, &id, &"x".repeat(100 * 1024)).await;
    assert_eq!(status, 200, "exactly 100 KiB is accepted: {body}");
    client.post_json(routes::QUEUE_CLEAR, &json!({ "session_id": id })).await;

    let update = json!({ "session_id": id, "item_id": "nope", "text": "x" });
    assert_eq!(client.post_json(routes::QUEUE_UPDATE, &update).await.0, 404, "unknown item");
    let remove = json!({ "session_id": id, "item_id": "nope" });
    assert_eq!(client.post_json(routes::QUEUE_REMOVE, &remove).await.0, 404, "unknown item on remove");
    let (_, body) = add(&client, &id, "kept").await;
    assert_eq!(item_ids(&body).len(), 1);
    let reorder = json!({ "session_id": id, "order": ["nope"] });
    assert_eq!(client.post_json(routes::QUEUE_REORDER, &reorder).await.0, 409, "reorder with a missing id");

    for n in 1..50 {
        assert_eq!(add(&client, &id, &format!("item {n}")).await.0, 200, "item {}", n + 1);
    }
    assert_eq!(add(&client, &id, "one too many").await.0, 409, "51st item");

    let store = store_of(&server);
    store.set_archived(&SessionId::new(id.clone()), Some(1)).expect("archive");
    assert_eq!(add(&client, &id, "late").await.0, 409, "archived session");
}

#[tokio::test]
async fn cancel_pauses_the_queue_and_resume_sends_the_item() {
    // Test 5: a cancelled turn pauses the queue; nothing is sent until QUEUE_RESUME.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;

    prompt(&client, &id, "slow work").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    let (status, body) = add(&client, &id, "after cancel").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(item_ids(&body).len(), 1);
    client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    events.wait_for("turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    // The hook runs after the batch is published, so the pause may land a moment after `Idle` is seen.
    let queue = queue_where(&server, &id, |q| q.paused).await;
    assert!(queue.paused, "the queue pauses after a cancel");
    assert_eq!(queue.items.len(), 1, "the item stays queued");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(texts(&prompts), ["slow work"], "nothing is sent while paused");

    let (status, body) = client.post_json(routes::QUEUE_RESUME, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("resumed user message", |v| is_user_message(v, "after cancel"), LIMIT).await;
    assert_eq!(texts(&prompts), ["slow work", "after cancel"]);
    let queue = queue_where(&server, &id, |q| q.items.is_empty()).await;
    assert!(!queue.paused && queue.items.is_empty());
}

#[tokio::test]
async fn cancel_flushes_when_pausing_after_cancel_is_off() {
    // Test 6: with `queue_pause_after_cancel = false` the queue flushes after a cancel.
    let settings = json!({ "conversation": { "queue_pause_after_cancel": false } });
    let (server, prompts) = recording_server(false, Some(settings)).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;

    prompt(&client, &id, "slow work").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    add(&client, &id, "after cancel").await;
    client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    events.wait_for("queued message sent", |v| is_user_message(v, "after cancel"), LIMIT).await;
    assert_eq!(texts(&prompts), ["slow work", "after cancel"]);
    assert!(!queue_where(&server, &id, |q| q.items.is_empty()).await.paused);
}

#[tokio::test]
async fn direct_prompt_with_queue_is_refused_and_paused_queue_accepts_it() {
    // Test 8: a direct prompt with a non-empty queue answers 409; with a paused queue it is accepted.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "slow hold").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    add(&client, &id, "waiting").await;

    let (status, body) = prompt(&client, &id, "jump").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["message"], "The queue is not empty; add the message to the queue.");

    client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    events.wait_for("idle after cancel", |v| is_state(v, "idle"), LIMIT).await;
    assert!(queue_where(&server, &id, |q| q.paused).await.paused);
    let (status, body) = prompt(&client, &id, "jump").await;
    assert_eq!(status, 200, "a paused queue lets a direct prompt through: {body}");
    wait_prompts(&prompts, 2).await;
    assert_eq!(texts(&prompts), ["slow hold", "jump"]);
    // The turn that ended normally runs the flush hook; a paused queue must stay untouched.
    events
        .wait_for(
            "direct turn ended",
            |v| is_kind(v, "turn_ended") && v.to_string().contains("end_turn"),
            LIMIT,
        )
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let queue = stored_queue(&server, &id);
    assert!(queue.paused && queue.items.len() == 1, "the paused queue is not flushed: {queue:?}");
    assert_eq!(texts(&prompts), ["slow hold", "jump"]);
}

#[tokio::test]
async fn restart_in_the_middle_of_a_turn_keeps_the_queue_paused() {
    // Test 7: after a restart the queue still holds its items and is paused.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "slow work").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    add(&client, &id, "first").await;
    add(&client, &id, "second").await;
    assert!(!stored_queue(&server, &id).paused);

    let dir = server.shutdown();
    let restarted = TestServer::start_on(Some(dir)).await;
    let queue = stored_queue(&restarted, &id);
    let queued: Vec<&str> = queue.items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(queued, ["first", "second"]);
    assert!(queue.paused, "the interrupted turn pauses the queue");
    assert_eq!(texts(&prompts), ["slow work"], "nothing was sent after the restart");
}

#[tokio::test]
async fn error_turn_pauses_the_queue_and_start_flushes() {
    // Test 15: a turn that ends in an error pauses the queue; an item added while `Starting` is sent when idle.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let (_, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    assert_eq!(add(&client, &id, "early").await.0, 200);
    events.wait_for("early message sent", |v| is_user_message(v, "early"), LIMIT).await;
    events.wait_for("idle after the early turn", is_idle, LIMIT).await;
    assert!(queue_where(&server, &id, |q| q.items.is_empty()).await.items.is_empty());

    prompt(&client, &id, "long error").await;
    add(&client, &id, "after error").await;
    events.wait_for("idle after the error turn", |v| is_idle(v) && texts(&prompts).len() == 2, LIMIT).await;
    let queue = queue_where(&server, &id, |q| q.paused).await;
    assert!(queue.paused, "an error turn pauses the queue");
    assert_eq!(queue.items.len(), 1, "the second item stays queued");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(texts(&prompts), ["early", "long error"]);

    let (status, body) = client.post_json(routes::QUEUE_RESUME, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("resumed message", |v| is_user_message(v, "after error"), LIMIT).await;
    assert_eq!(texts(&prompts), ["early", "long error", "after error"]);
}

#[tokio::test]
async fn steer_into_a_running_turn() {
    // Test 10: `steered`, a user message event while the state stays `Running`, `steered: <text>` in the transcript.
    let (server, _prompts) = recording_server(true, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "slow hold").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;

    let (status, body) = client.post_json(routes::STEER, &json!({ "session_id": id, "text": "aside" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["mode"], "steered");
    events.wait_for("steered user message", |v| is_user_message(v, "aside"), LIMIT).await;
    let (_, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert!(transcript["items"].to_string().contains("steered: aside"), "{transcript}");
    assert_eq!(transcript["session"]["state"]["state"], "running");
}

#[tokio::test]
async fn steer_without_capability_is_unsupported_and_queues_nothing() {
    // Test 11: `steer = false` answers 422 with the sentence; no event, nothing queued.
    let (server, _prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "slow hold").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;

    let (status, body) =
        client.post_json(routes::STEER, &json!({ "session_id": id, "text": "too late" })).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["message"], "This agent cannot take messages while it works. Queue the message instead.");
    assert!(stored_queue(&server, &id).items.is_empty());
    let seen = events.wait_for("a steered event", |v| is_user_message(v, "too late"), LIMIT);
    assert!(tokio::time::timeout(Duration::from_millis(400), seen).await.is_err(), "no event is published");
}

#[tokio::test]
async fn steer_on_idle_session_sends_as_prompt() {
    // Test 12: an idle session has no turn to steer, so the message is sent as a new prompt and a turn runs.
    let (server, prompts) = recording_server(true, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;

    let (status, body) = client.post_json(routes::STEER, &json!({ "session_id": id, "text": "nudge" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["mode"], "sent_as_prompt");
    events.wait_for("turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    assert_eq!(texts(&prompts), ["nudge"]);
}

#[tokio::test]
async fn unknown_session_and_attachment_are_not_found() {
    // Test 13 and the session half of test 4: unknown attachment ids answer 404 on add and on steer.
    let (server, _prompts) = recording_server(true, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    assert_eq!(add(&client, "does-not-exist", "hello").await.0, 404, "unknown session");
    let id = create_idle(&client, &mut events).await;

    let body = json!({ "session_id": id, "text": "see file", "attachments": ["no-such-attachment"] });
    assert_eq!(client.post_json(routes::QUEUE_ADD, &body).await.0, 404, "unknown attachment on add");
    prompt(&client, &id, "slow hold").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    assert_eq!(client.post_json(routes::STEER, &body).await.0, 404, "unknown attachment on steer");
    assert!(stored_queue(&server, &id).items.is_empty());
}

#[tokio::test]
async fn all_routes_need_a_session_cookie_and_a_csrf_header() {
    // Test 14: 401 without a cookie, 403 without the CSRF header.
    let (server, _prompts) = recording_server(true, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    let body = json!({ "session_id": id, "text": "x", "item_id": "i", "order": [] });
    let anonymous = reqwest::Client::new();
    for route in [
        routes::QUEUE_ADD,
        routes::QUEUE_UPDATE,
        routes::QUEUE_REMOVE,
        routes::QUEUE_REORDER,
        routes::QUEUE_CLEAR,
        routes::QUEUE_RESUME,
        routes::STEER,
    ] {
        let url = server.url(route);
        let resp = anonymous.post(&url).json(&body).send().await.expect("post");
        assert_eq!(resp.status(), 401, "{route} without a cookie");
        let resp = client.http.post(&url).json(&body).send().await.expect("post");
        assert_eq!(resp.status(), 403, "{route} without the CSRF header");
        let resp =
            client.http.post(&url).header(CSRF_HEADER, "wrong").json(&body).send().await.expect("post");
        assert_eq!(resp.status(), 403, "{route} with a wrong CSRF header");
    }
    assert!(stored_queue(&server, &id).items.is_empty());
}

#[tokio::test]
async fn a_send_the_agent_does_not_accept_keeps_the_item_pauses_and_adds_a_notice() {
    // The item leaves the queue only once the send was accepted. Here the send fails (the attachment cannot be
    // resolved): the item stays at the head, the queue pauses and an error notice is added.
    let (server, prompts) = recording_server(false, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    let meta = AttachmentMeta {
        id: AttachmentId::new("att-1".to_owned()),
        name: "notes.txt".to_owned(),
        mime: "text/plain".to_owned(),
        kind: AttachmentKind::Text,
        size: 5,
    };
    let record = AttachmentRecord { meta, sha256: "0".repeat(64), created_at_ms: 1 };
    store_of(&server).attachment_insert(&record).expect("insert attachment");

    prompt(&client, &id, "slow hold").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    let body = json!({ "session_id": id, "text": "with file", "attachments": ["att-1"] });
    let (status, answer) = client.post_json(routes::QUEUE_ADD, &body).await;
    assert_eq!(status, 200, "{answer}");
    client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    events.wait_for("idle", is_idle, LIMIT).await;
    queue_where(&server, &id, |q| q.paused).await;

    client.post_json(routes::QUEUE_RESUME, &json!({ "session_id": id })).await;
    let notice = |v: &Value| is_kind(v, "item_added") && v.to_string().contains("could not be sent");
    events.wait_for("error notice", notice, LIMIT).await;
    let queue = queue_where(&server, &id, |q| q.paused).await;
    assert!(queue.paused, "a failed send pauses the queue");
    assert_eq!(queue.items.len(), 1, "the item is still queued: {queue:?}");
    assert_eq!(queue.items[0].text, "with file");
    assert_eq!(texts(&prompts), ["slow hold"]);
}
