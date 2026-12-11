//! Dirigent P0 server/session fixes: persisted sandbox on resume/fork, honest cancel/permission acks,
//! double-resume refusal and snapshot sequence consistency (audit 02-server-sessions S-01..S-04).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::similar_names)]

mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_types::SessionId;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::ws::Events;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(30);

fn is_idle_for(id: &str) -> impl Fn(&Value) -> bool {
    move |v: &Value| {
        v["type"] == "event"
            && v["event"]["session_id"] == id
            && v["event"]["kind"]["type"] == "state_changed"
            && v["event"]["kind"]["data"]["state"] == "idle"
    }
}

async fn create_with_sandbox(client: &Client, sandbox: bool) -> String {
    let (status, created) =
        client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "sandbox": sandbox })).await;
    assert_eq!(status, 200, "{created}");
    created["id"].as_str().expect("id").to_owned()
}

/// Waits until the session's driver is gone from this process (close processed by the forwarder).
async fn wait_until_not_live(server: &TestServer, id: &str) {
    let sid = SessionId::new(id);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while server.app.sessions.is_live(&sid) {
        assert!(tokio::time::Instant::now() < deadline, "session never stopped being live");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// S-04: an answer for an unknown permission request is 404, and cancelling with no turn running is
/// 409 — neither is the old false 200.
#[tokio::test]
async fn unknown_permission_is_404_and_idle_cancel_is_409() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_with_sandbox(&client, false).await;
    events.wait_for("idle", is_idle_for(&id), LIMIT).await;

    let (status, body) = client
        .post_json(
            routes::ANSWER_PERMISSION,
            &json!({ "session_id": id, "request_id": "no-such-request", "option_id": "allow" }),
        )
        .await;
    assert_eq!(status, 404, "{body}");

    let (status, body) = client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    assert_eq!(status, 409, "{body}");
}

/// S-03 (double-resume half): resuming an already running session is 409 and starts no second agent.
#[tokio::test]
async fn double_resume_is_refused_and_starts_no_second_agent() {
    let driver = MockDriver::builder("mock").agent_session_ids(true).build();
    let starts = driver.starts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_with_sandbox(&client, false).await;
    events.wait_for("idle", is_idle_for(&id), LIMIT).await;
    assert_eq!(starts.snapshot().len(), 1);

    let (status, _) = client.post_json(routes::CLOSE_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    wait_until_not_live(&server, &id).await;

    let (status, body) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("idle after resume", is_idle_for(&id), LIMIT).await;
    assert_eq!(starts.snapshot().len(), 2, "the resume started the agent exactly once");

    let (status, body) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(starts.snapshot().len(), 2, "the refused resume must not start a second agent");
}

/// S-01: the sandbox choice is persisted on the session row at creation, re-applied on resume, and
/// copied to the fork — whose own start carries it too.
#[tokio::test]
async fn sandbox_choice_persists_and_is_reapplied_on_resume_and_fork() {
    let driver = MockDriver::builder("mock").agent_session_ids(true).build();
    let starts = driver.starts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_with_sandbox(&client, true).await;
    events.wait_for("idle", is_idle_for(&id), LIMIT).await;

    let sid = SessionId::new(&id);
    assert_eq!(server.app.store.session_sandbox(&sid).expect("sandbox row"), Some(Some(true)));
    assert_eq!(starts.snapshot()[0].sandbox, Some(true), "creation start carries the choice");

    // One turn of history, then close and resume: the resume start must re-apply the stored choice.
    let (status, _) =
        client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "hello sandbox" })).await;
    assert_eq!(status, 200);
    events.wait_for("idle after prompt", is_idle_for(&id), LIMIT).await;

    let (status, _) = client.post_json(routes::CLOSE_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    wait_until_not_live(&server, &id).await;

    let (status, body) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("idle after resume", is_idle_for(&id), LIMIT).await;
    let resumed_start = starts.snapshot().last().expect("resume start").clone();
    assert_eq!(
        resumed_start.sandbox,
        Some(true),
        "resume re-applies the stored sandbox choice: {resumed_start:?}"
    );

    // Fork: the fork row carries the choice and its start applies it.
    let (status, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    let reply_id = transcript["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["type"] == "agent_message")
        .expect("agent reply")["id"]
        .as_str()
        .expect("reply id")
        .to_owned();
    let (status, body) = client
        .post_json(
            routes::FORK_SESSION,
            &json!({ "session_id": id, "anchor": { "kind": "after_reply", "message_id": reply_id } }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let fork_id = body["session"]["id"].as_str().expect("fork id").to_owned();
    let fork_sid = SessionId::new(&fork_id);
    assert_eq!(server.app.store.session_sandbox(&fork_sid).expect("fork sandbox row"), Some(Some(true)));
    events.wait_for("fork idle", is_idle_for(&fork_id), LIMIT).await;
    let fork_start = starts.snapshot().last().expect("fork start").clone();
    assert_eq!(fork_start.sandbox, Some(true), "fork start re-applies the stored sandbox choice");
}

/// S-02: bootstrap and transcript sequences never skip an event — everything published after the
/// returned sequence is reachable by replay from it, and the snapshot reflects the state at its sequence.
#[tokio::test]
async fn snapshot_sequences_cover_every_later_event() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_with_sandbox(&client, false).await;
    events.wait_for("idle", is_idle_for(&id), LIMIT).await;

    let (status, boot) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
    assert_eq!(status, 200);
    let boot_seq = boot["event_seq"].as_u64().expect("bootstrap event_seq");
    let listed =
        boot["sessions"].as_array().expect("sessions").iter().find(|s| s["id"] == id).expect("listed");
    assert_eq!(listed["state"]["state"], "idle", "bootstrap snapshot state at its sequence");

    let (status, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{transcript}");
    let transcript_seq = transcript["event_seq"].as_u64().expect("transcript event_seq");
    assert!(transcript_seq >= boot_seq, "transcript sequence {transcript_seq} after bootstrap {boot_seq}");

    // A later turn: every event it publishes must be reachable by replay from the transcript sequence.
    let (status, _) =
        client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "echo seqcheck" })).await;
    assert_eq!(status, 200);
    events.wait_for("idle after prompt", is_idle_for(&id), LIMIT).await;

    let replay = server.hub.replay_since(transcript_seq).expect("replay available");
    let later_idle = replay.iter().any(|(seq, envelope)| {
        *seq > transcript_seq
            && matches!(
                envelope,
                dirigent_server::hub::Envelope::Session(event)
                    if event.session_id.as_str() == id
                        && matches!(
                            event.kind,
                            dirigent_types::SessionEventKind::StateChanged(
                                dirigent_types::SessionState::Idle
                            )
                        )
            )
    });
    assert!(later_idle, "the post-snapshot Idle must be replayable from the transcript sequence");

    let (status, boot2) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
    assert_eq!(status, 200);
    let boot2_seq = boot2["event_seq"].as_u64().expect("second bootstrap event_seq");
    assert!(boot2_seq > transcript_seq, "sequence advanced past the transcript snapshot");
}
