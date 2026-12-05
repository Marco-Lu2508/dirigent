//! A prompt that arrives while a lazy resume is in flight is refused with 409, even when the session already has its
//! command channel and only its first `Idle` is outstanding. The interleaving is forced with the mock driver's
//! `hold_idle` gate, so no timing is involved.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::sync::Arc;
use std::time::Duration;

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::ws::Events;
use support::{Client, TestOptions, TestServer};
use tokio::sync::Notify;

const LIMIT: Duration = Duration::from_secs(30);

fn is_kind(v: &Value, kind: &str) -> bool {
    v["type"] == "event" && v["event"]["kind"]["type"] == kind
}

fn is_idle(v: &Value) -> bool {
    is_kind(v, "state_changed") && v["event"]["kind"]["data"]["state"] == "idle"
}

async fn prompt(client: &Client, id: &str, text: &str) -> (u16, Value) {
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text })).await
}

/// Two prompts to a closed session; the second arrives after the driver handed over its command channel but before it
/// reported `Idle`. The second must get 409 at once. The first, whose start was never disturbed, is accepted.
#[tokio::test]
async fn a_prompt_while_the_driver_is_still_starting_is_refused_not_sent_into_the_start() {
    let first = MockDriver::builder("mock").agent_session_ids(true).restores(true).build();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![first.arc()]), ..TestOptions::default() })
            .await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();
    events.wait_for("idle", is_idle, LIMIT).await;
    let dir = server.shutdown();

    let gate = Arc::new(Notify::new());
    let held = MockDriver::builder("mock")
        .agent_session_ids(true)
        .restores(true)
        .hold_idle(Arc::clone(&gate))
        .build();
    let starts = held.starts();
    let restarted = TestServer::start_with(TestOptions {
        agents: Some(vec![held.arc()]),
        data_dir: Some(dir),
        ..TestOptions::default()
    })
    .await;
    let client = Arc::new(Client::pair(&restarted).await);
    let mut events = Events::open(&restarted, None).await;

    let a = {
        let (client, id) = (Arc::clone(&client), id.clone());
        tokio::spawn(async move { prompt(&client, &id, "slow a").await })
    };
    // The capabilities event is published right after the driver's command channel is installed; the held driver has
    // not reported `Idle` yet.
    events.wait_for("driver handed over its channel", |v| is_kind(v, "capabilities_changed"), LIMIT).await;

    let (status, body) = tokio::time::timeout(Duration::from_secs(5), prompt(&client, &id, "slow b"))
        .await
        .expect("the second prompt must be refused while the start is held, not queued in the driver");
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["message"], "The session is still starting.", "{body}");

    gate.notify_one();
    let (status, body) = a.await.expect("join a");
    assert_eq!(status, 200, "the start that was never disturbed accepts its prompt: {body}");
    assert_eq!(starts.snapshot().len(), 1, "the agent started once");
}
