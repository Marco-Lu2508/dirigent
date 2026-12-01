//! CV-06 acceptance tests: one sequence for session and global events, resume and resync, the mock keyword table,
//! steering on the mock, and the readable `wait_for` timeout.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, StartSession};
use dirigent_protocol::routes;
use dirigent_server::hub::RING_CAPACITY;
use dirigent_types::{
    AgentBinding, AgentCapabilities, GlobalEvent, NoticeLevel, PromptInput, SessionEvent, SessionEventKind,
    SessionId, SteerMode,
};
use futures::FutureExt;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::ws::{Events, FRAME_WAIT};
use support::{Client, TestOptions, TestServer};

/// Whether a frame is a session event whose kind has the given `type`.
fn is_kind(frame: &Value, kind: &str) -> bool {
    frame["type"] == "event" && frame["event"]["kind"]["type"] == kind
}

/// Whether a frame is a `state_changed` event to `state`.
fn is_state(frame: &Value, state: &str) -> bool {
    is_kind(frame, "state_changed") && frame["event"]["kind"]["data"]["state"] == state
}

/// The `type` of each session event in `turn`, in order.
fn kinds(turn: &[Value]) -> Vec<String> {
    turn.iter().map(|frame| frame["event"]["kind"]["type"].as_str().unwrap_or_default().to_owned()).collect()
}

/// Creates a session on the mock agent and waits until it is idle. Returns the client, the event stream and the id.
async fn idle_session(server: &TestServer) -> (Client, Events, String) {
    let client = Client::pair(server).await;
    let seq0 = server.hub.server_seq();
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().expect("id").to_owned();
    // Replaying from before the create also yields the start events, so the idle state is never missed.
    let mut events = Events::open(server, Some(seq0)).await;
    events.wait_for("the new session to become idle", |m| is_state(m, "idle"), FRAME_WAIT).await;
    (client, events, id)
}

/// Sends a prompt and returns every event of its turn: from the user message to the next `idle` state.
async fn run_turn(client: &Client, events: &mut Events, id: &str, text: &str) -> Vec<Value> {
    let (status, _) = client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text })).await;
    assert_eq!(status, 200, "prompt {text:?} must be accepted");
    let mut turn = Vec::new();
    loop {
        let frame =
            events.wait_for("the next session event of the turn", |m| m["type"] == "event", FRAME_WAIT).await;
        let finished = is_state(&frame, "idle");
        turn.push(frame);
        if finished {
            return turn;
        }
    }
}

/// Test 1: a global event reaches a WebSocket client with the number after a session event; no gap.
#[tokio::test]
async fn global_event_follows_session_event_without_gap() {
    let server = TestServer::start().await;
    let mut events = Events::open(&server, None).await;
    let session = SessionId::new("transport-session");
    let session_seq = server.hub.publish(SessionEvent {
        session_id: session,
        kind: SessionEventKind::TitleChanged("first".to_owned()),
    });
    let global_seq = server.hub.publish_global(GlobalEvent::HistoryChanged { revision: 7 });
    assert_eq!(global_seq, session_seq + 1, "the global event takes the next number");

    let session_frame =
        events.wait_for("the session event", |m| is_kind(m, "title_changed"), FRAME_WAIT).await;
    assert_eq!(session_frame["seq"], session_seq);
    let global_frame = events.wait_for("the global event", |m| m["type"] == "global", FRAME_WAIT).await;
    assert_eq!(global_frame["seq"], global_seq);
    assert_eq!(global_frame["event"]["type"], "history_changed");
    assert_eq!(global_frame["event"]["data"]["revision"], 7);

    // A session event after the global one continues the same sequence.
    let next = server.hub.publish(SessionEvent {
        session_id: SessionId::new("transport-session"),
        kind: SessionEventKind::TitleChanged("second".to_owned()),
    });
    assert_eq!(next, global_seq + 1);
    let last = events.wait_for("the second session event", |m| is_kind(m, "title_changed"), FRAME_WAIT).await;
    assert_eq!(last["seq"], next);
}

/// Test 2: resume from a number returns both kinds in order; a ring overflow still ends in `Resync`.
#[tokio::test]
async fn resume_replays_both_kinds_in_order_and_overflow_resyncs() {
    let server = TestServer::start().await;
    let since = server.hub.server_seq();
    let session = SessionId::new("resume-session");
    let a = server.hub.publish(SessionEvent {
        session_id: session.clone(),
        kind: SessionEventKind::TitleChanged("a".to_owned()),
    });
    let g = server.hub.publish_global(GlobalEvent::HistoryChanged { revision: 1 });
    let b = server
        .hub
        .publish(SessionEvent { session_id: session, kind: SessionEventKind::TitleChanged("b".to_owned()) });

    let mut events = Events::open(&server, Some(since)).await;
    let first = events.wait_for("the first replayed frame", |m| m["type"] != "hello", FRAME_WAIT).await;
    let second = events.wait_for("the second replayed frame", |m| m["type"] != "hello", FRAME_WAIT).await;
    let third = events.wait_for("the third replayed frame", |m| m["type"] != "hello", FRAME_WAIT).await;
    assert_eq!((first["type"].as_str(), first["seq"].as_u64()), (Some("event"), Some(a)));
    assert_eq!((second["type"].as_str(), second["seq"].as_u64()), (Some("global"), Some(g)));
    assert_eq!((third["type"].as_str(), third["seq"].as_u64()), (Some("event"), Some(b)));

    // Publish more than the ring holds: the old resume point is gone, so the answer is `resync`.
    let stale = server.hub.server_seq();
    for revision in 0..=RING_CAPACITY as u64 {
        server.hub.publish_global(GlobalEvent::HistoryChanged { revision });
    }
    let mut stale_client = Events::open(&server, Some(stale)).await;
    let resync = stale_client.wait_for("the resync answer", |m| m["type"] == "resync", FRAME_WAIT).await;
    assert_eq!(resync["server_seq"], server.hub.server_seq());
}

/// Test 3a: each keyword of the mock table gives exactly the listed events, in order.
#[tokio::test]
async fn mock_keyword_table_gives_the_listed_events() {
    let driver = MockDriver::builder("mock").build();
    let starts = driver.starts();
    let prompts = driver.prompts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let (client, mut events, id) = idle_session(&server).await;

    // `long` answers after a delay and otherwise behaves like the plain turn.
    let turn = run_turn(&client, &mut events, &id, "long hi").await;
    // Auto title, capabilities and activity events are other tasks' concerns; compare only the turn's own kinds.
    let turn_kinds: Vec<String> = kinds(&turn)
        .into_iter()
        .filter(|k| !matches!(k.as_str(), "title_changed" | "capabilities_changed" | "activity_changed"))
        .collect();
    assert_eq!(
        turn_kinds,
        [
            "item_added",
            "state_changed",
            "agent_message_chunk",
            "agent_message_chunk",
            "turn_ended",
            "state_changed"
        ]
    );
    let end = turn.iter().find(|m| is_kind(m, "turn_ended")).expect("turn_ended");
    assert_eq!(end["event"]["kind"]["data"]["stop_reason"], "end_turn");

    let turn = run_turn(&client, &mut events, &id, "usage").await;
    assert_eq!(kinds(&turn).last().map(String::as_str), Some("state_changed"));
    let usage = turn.iter().find(|m| is_kind(m, "usage_updated")).expect("usage_updated");
    assert_eq!(
        (usage["event"]["kind"]["data"]["used"].as_u64(), usage["event"]["kind"]["data"]["size"].as_u64()),
        (Some(4200), Some(10_000))
    );

    // CV-17: a zero-usage report is dropped before it is stored or published.
    let turn = run_turn(&client, &mut events, &id, "usage0").await;
    assert!(turn.iter().all(|m| !is_kind(m, "usage_updated")), "zero usage must not be published");

    let turn = run_turn(&client, &mut events, &id, "commands").await;
    let commands = turn.iter().find(|m| is_kind(m, "commands_changed")).expect("commands_changed");
    let names: Vec<&str> = commands["event"]["kind"]["data"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, ["compact", "review"]);

    // The previous turn's `ActivityChanged` (CV-16) is published after its `Idle`, so it lands in this turn's frames.
    let turn = run_turn(&client, &mut events, &id, "/compact").await;
    assert_eq!(
        kinds(&turn),
        [
            "activity_changed",
            "item_added",
            "state_changed",
            "item_added",
            "usage_updated",
            "item_added",
            "turn_ended",
            "state_changed"
        ]
    );
    assert_eq!(turn[3]["event"]["kind"]["data"]["status"], "in_progress");
    assert_eq!(turn[4]["event"]["kind"]["data"]["used"], 800);
    assert_eq!(turn[5]["event"]["kind"]["data"]["status"], "completed");
    assert_eq!(turn[5]["event"]["kind"]["data"]["summary"], "mock summary");

    let turn = run_turn(&client, &mut events, &id, "title:Hello there").await;
    let title = turn.iter().find(|m| is_kind(m, "title_changed")).expect("title_changed");
    assert_eq!(title["event"]["kind"]["data"], "Hello there");

    // `error`: a notice and Idle, with no `turn_ended` (the real driver's path when a prompt fails).
    let turn = run_turn(&client, &mut events, &id, "error").await;
    assert_eq!(
        kinds(&turn),
        ["activity_changed", "item_added", "state_changed", "item_added", "state_changed"]
    );
    assert_eq!(turn[3]["event"]["kind"]["data"]["type"], "notice");
    assert_eq!(turn[3]["event"]["kind"]["data"]["level"], "error");
    assert!(turn.iter().all(|m| !is_kind(m, "turn_ended")), "the error path must not end the turn");

    let turn = run_turn(&client, &mut events, &id, "echo hi").await;
    let chunk = turn.iter().find(|m| is_kind(m, "agent_message_chunk")).expect("chunk");
    assert_eq!(chunk["event"]["kind"]["data"]["text"], "text=echo hi;attachments=;context=none");

    // Recorders: one StartSession for the session, and every prompt as the driver received it.
    assert_eq!(starts.snapshot().len(), 1);
    let texts: Vec<String> = prompts.snapshot().into_iter().map(|p| p.text).collect();
    assert_eq!(texts.last().map(String::as_str), Some("echo hi"));
    assert!(texts.contains(&"/compact".to_owned()));
}

/// Test 3b: steering while a turn runs, with no turn, and with the capability off.
#[tokio::test]
async fn steer_in_three_situations() {
    let steerable = MockDriver::builder("steer")
        .capabilities(AgentCapabilities { cancel: true, steer: true, ..AgentCapabilities::default() })
        .build();
    let mut handle = steerable.start_session(StartSession::new(".")).await.expect("start");
    // Starting then Idle.
    for _ in 0..2 {
        handle.events.recv().await.expect("startup event");
    }

    // No turn yet: the answer is `NoActiveTurn`.
    let (reply, outcome) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::Steer { input: PromptInput::text("early"), reply })
        .await
        .expect("send");
    assert!(matches!(outcome.await.expect("reply"), Err(DriverError::NoActiveTurn)));

    // A running (slow) turn: steering is accepted and emits the user message and the chunk.
    let (accepted, started) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::Prompt { text: "slow work".to_owned(), accepted })
        .await
        .expect("send");
    started.await.expect("reply").expect("prompt accepted");
    let (reply, outcome) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::Steer { input: PromptInput::text("more"), reply })
        .await
        .expect("send");
    assert_eq!(outcome.await.expect("reply").expect("steered"), SteerMode::Steered);
    // The turn's own events come first; read until both steering events have arrived.
    let mut steered_message = false;
    let mut steered_chunk = false;
    while !(steered_message && steered_chunk) {
        let kind =
            tokio::time::timeout(FRAME_WAIT, handle.events.recv()).await.expect("timely").expect("event");
        match kind {
            SessionEventKind::ItemAdded(dirigent_types::TranscriptItem::UserMessage { text, .. })
                if text == "more" =>
            {
                steered_message = true;
            }
            SessionEventKind::AgentMessageChunk { text, .. } if text == "steered: more" => {
                steered_chunk = true;
            }
            _ => {}
        }
    }

    // Without the capability: `Unsupported`.
    let plain = MockDriver::new("plain", true);
    let plain_handle = plain.start_session(StartSession::new(".")).await.expect("start");
    let (reply, outcome) = tokio::sync::oneshot::channel();
    plain_handle
        .commands
        .send(SessionCommand::Steer { input: PromptInput::text("x"), reply })
        .await
        .expect("send");
    assert!(matches!(outcome.await.expect("reply"), Err(DriverError::Unsupported(_))));
}

/// Test 3c: a start with `resume` emits `Info` if the agent restores, otherwise `Warning`.
#[tokio::test]
async fn resume_start_emits_a_notice_by_restore_support() {
    for (restores, level) in [(true, NoticeLevel::Info), (false, NoticeLevel::Warning)] {
        let driver = MockDriver::builder("resume").restores(restores).build();
        let mut handle = driver
            .start_session(StartSession {
                resume: Some(AgentBinding { agent_session_id: "old".to_owned(), ..AgentBinding::default() }),
                ..StartSession::new(".")
            })
            .await
            .expect("start");
        let mut found = None;
        for _ in 0..3 {
            let kind =
                tokio::time::timeout(FRAME_WAIT, handle.events.recv()).await.expect("timely").expect("event");
            if let SessionEventKind::ItemAdded(dirigent_types::TranscriptItem::Notice { level, .. }) = kind {
                found = Some(level);
                break;
            }
        }
        assert_eq!(found, Some(level), "restores = {restores}");
    }
}

/// Test 4: `wait_for` fails with a message that names the predicate once the timeout has passed.
#[tokio::test]
async fn wait_for_timeout_names_the_predicate() {
    let server = TestServer::start().await;
    let mut events = Events::open(&server, None).await;
    let outcome = std::panic::AssertUnwindSafe(events.wait_for(
        "the frame named never-arrives",
        |_| false,
        Duration::from_millis(200),
    ))
    .catch_unwind()
    .await;
    let payload = outcome.expect_err("the wait must time out");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()));
    let message = message.expect("panic message");
    assert!(message.contains("the frame named never-arrives"), "message was: {message}");
}
