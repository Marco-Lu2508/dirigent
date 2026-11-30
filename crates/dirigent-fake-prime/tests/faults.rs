//! Acceptance tests 8–9 of P1-PRT3: one test per Fault variant, and 50
//! concurrent sessions with their own sequences.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::time::Duration;

use dirigent_fake_prime::{Fault, Scenario};
use serde_json::json;
use support::{Client, WAIT, attach, create_session, prompt, setup};

/// 8a. `DropConnections` closes the client's socket; the daemon keeps running.
#[tokio::test]
async fn fault_drop_connections_closes_client() {
    let (fake, mut client) = setup(Scenario::default()).await;
    fake.fault(Fault::DropConnections).await;
    assert!(client.frame().await.is_none(), "stream must end");
    fake.stop();
}

/// 8b. `Restart` sends `daemon_closing {reason: update}`, then drops; the new
///     generation makes older cursors report `event_generation_changed`.
#[tokio::test]
async fn fault_restart_sends_closing_then_drops() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    fake.fault(Fault::Restart { new_generation: true }).await;
    let closing = client.until(|v| v["type"] == "daemon_closing").await;
    assert_eq!(closing["reason"], "update");
    assert!(client.frame().await.is_none());
    fake.stop();
}

/// 8c. `Rebind` sends `session_binding` with the new active id to attached clients.
#[tokio::test]
async fn fault_rebind_sends_session_binding() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    fake.fault(Fault::Rebind { active_session_id: active.clone() }).await;
    let b = client.until(|v| v["type"] == "session_binding").await;
    assert_eq!(b["previousActiveSessionId"], active);
    assert_eq!(b["activeSessionId"], format!("{active}r"));
    fake.stop();
}

/// 8d. `Closing` sends `daemon_closing` with the given reason to every client.
#[tokio::test]
async fn fault_closing_sends_reason() {
    let (fake, mut client) = setup(Scenario::default()).await;
    fake.fault(Fault::Closing { reason: "shutdown".into() }).await;
    let c = client.until(|v| v["type"] == "daemon_closing").await;
    assert_eq!(c["reason"], "shutdown");
    fake.stop();
}

/// 8e. `KillWorker` sends `session_closed {reason: killed}` and archives the session.
#[tokio::test]
async fn fault_kill_worker_sends_session_closed() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    fake.fault(Fault::KillWorker { active_session_id: active.clone() }).await;
    let c = client.until(|v| v["type"] == "session_closed").await;
    assert_eq!(c["reason"], "killed");
    fake.stop();
}

/// 8f. `MalformedNextMessage` makes the next outgoing line invalid JSON.
#[tokio::test]
async fn fault_malformed_next_message_is_invalid_json() {
    let (fake, mut client) = setup(Scenario::default()).await;
    fake.fault(Fault::MalformedNextMessage).await;
    let envelope = json!({
        "type": "command", "id": "m",
        "protocol": {"name": "prime-agent.daemon", "version": 7},
        "command": {"type": "list"},
    });
    client.write_line(&envelope.to_string()).await;
    let line = client.next_line().await.expect("a line");
    assert!(
        serde_json::from_str::<serde_json::Value>(&line).is_err(),
        "next line must be invalid JSON, got: {line}"
    );
    fake.stop();
}

/// 8g. `SlowReplies` delays each response by the given duration.
#[tokio::test]
async fn fault_slow_replies_delays_responses() {
    let (fake, mut client) = setup(Scenario::default()).await;
    fake.fault(Fault::SlowReplies(Duration::from_millis(300))).await;
    let start = std::time::Instant::now();
    client.request(json!({"type": "list"})).await;
    assert!(start.elapsed() >= Duration::from_millis(300));
    fake.stop();
}

/// 9. 50 concurrent sessions each complete a turn with their own gap-free sequences.
#[tokio::test]
async fn fifty_sessions_run_concurrently() {
    let (fake, mut seed) = setup(Scenario::default()).await;
    let mut tasks = Vec::new();
    for n in 0..50 {
        let socket = fake.socket.clone();
        tasks.push(tokio::spawn(async move {
            let mut c = Client::connect(&socket).await;
            c.frame().await.expect("hello");
            let active = create_session(&mut c).await;
            attach(&mut c, &active).await;
            prompt(&mut c, &active, &format!("s{n}")).await;
            let mut seqs = Vec::new();
            loop {
                let ev = tokio::time::timeout(WAIT, c.until(|v| v["type"] == "session_event"))
                    .await
                    .expect("event");
                if ev["activeSessionId"] != active {
                    continue;
                }
                seqs.push(ev["meta"]["sequence"].as_u64().expect("sequence"));
                if ev["event"]["type"] == "agent_end" {
                    break;
                }
            }
            (active, seqs)
        }));
    }
    let mut ids = std::collections::HashSet::new();
    for t in tasks {
        let (active, seqs) = t.await.expect("task");
        assert!(ids.insert(active.clone()), "duplicate active id");
        let expected: Vec<u64> = (1..=seqs.len() as u64).collect();
        assert_eq!(seqs, expected);
    }
    assert_eq!(ids.len(), 50);
    seed.request(json!({"type": "list"})).await;
    fake.stop();
}
