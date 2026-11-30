//! Acceptance tests 1–4 of P1-PRT3: hello, envelope rules, create/attach/prompt
//! sequences and replay status.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_fake_prime::Scenario;
use serde_json::json;
use support::{Client, attach, create_session, prompt, recorded_s1_events, setup, with_prompt_placeholder};

/// 1. The hello arrives within 100 ms with protocol 7 and the Prime fields.
#[tokio::test]
async fn hello_arrives_first_with_version_7() {
    let fake = dirigent_fake_prime::FakePrime::start(Scenario::default());
    let mut client = Client::connect(&fake.socket).await;
    let hello = tokio::time::timeout(std::time::Duration::from_millis(100), client.frame())
        .await
        .expect("hello within 100 ms")
        .expect("frame");
    assert_eq!(hello["type"], "daemon_hello");
    assert_eq!(hello["protocol"]["name"], "prime-agent.daemon");
    assert_eq!(hello["protocol"]["version"], 7);
    assert_eq!(hello["schemaRevision"], 30);
    assert!(hello["serverCapabilities"].as_array().is_some_and(|a| !a.is_empty()));
    fake.stop();
}

/// 2. A bare command and a version-6 envelope each get an error response.
#[tokio::test]
async fn bare_command_and_old_envelope_are_refused() {
    let (fake, mut client) = setup(Scenario::default()).await;
    client.write_line(r#"{"type":"list"}"#).await;
    let bare = client.until(|v| v["type"] == "response").await;
    assert_eq!(bare["success"], false);
    assert_eq!(bare["error"], "Daemon commands require protocol 7 or newer");

    client
        .write_line(
            r#"{"type":"command","id":"old","protocol":{"name":"prime-agent.daemon","version":6},"command":{"type":"list"}}"#,
        )
        .await;
    let old = client.until(|v| v["type"] == "response" && v["id"] == "old").await;
    assert_eq!(old["success"], false);
    assert_eq!(old["error"], "Daemon commands require protocol 7 or newer");
    fake.stop();
}

/// 2b. An unknown command type answers with Prime's exact message.
#[tokio::test]
async fn unknown_command_uses_prime_message() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let r = client.request(json!({"type": "retire_continuations"})).await;
    assert_eq!(r["success"], false);
    assert_eq!(r["error"], "Unknown daemon command: retire_continuations");
    fake.stop();
}

/// 3. create, attach and prompt play the recorded S1 turn: the same event kinds in the
///    same order as the T1 fixture, with sequences 1..n and no gap.
#[tokio::test]
async fn prompt_plays_recorded_s1_turn() {
    let recorded = recorded_s1_events();
    let expected_kinds: Vec<String> =
        recorded.iter().map(|e| e["type"].as_str().expect("event kind").to_string()).collect();
    let templated: Vec<serde_json::Value> = recorded.iter().map(with_prompt_placeholder).collect();
    assert_eq!(
        Scenario::default().turns,
        vec![templated],
        "bundled scenario must be the recorded S1 turn with {{text}}"
    );

    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    prompt(&mut client, &active, "hello").await;

    let mut kinds = Vec::new();
    let mut seqs = Vec::new();
    loop {
        let ev = client.until(|v| v["type"] == "session_event").await;
        kinds.push(ev["event"]["type"].as_str().expect("kind").to_string());
        seqs.push(ev["meta"]["sequence"].as_u64().expect("sequence"));
        if ev["event"]["type"] == "agent_end" {
            break;
        }
    }
    assert_eq!(kinds, expected_kinds, "played kinds and order must equal the fixture");
    let gap_free: Vec<u64> = (1..=kinds.len() as u64).collect();
    assert_eq!(seqs, gap_free, "sequences must be 1..n with no gap");
    fake.stop();
}

/// 4. Replay status: complete at the current cursor, unavailable when older,
///    and `event_generation_changed` for another generation.
#[tokio::test]
async fn replay_status_follows_prime_rules() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    prompt(&mut client, &active, "hi").await;
    client.until(|v| v["event"]["type"] == "agent_end").await;

    let fresh = attach(&mut client, &active).await;
    let cursor = fresh["data"]["lastEventCursor"].clone();
    let last = cursor["sequence"].as_u64().expect("sequence");
    assert!(last >= 5);

    let complete =
        client.request(json!({"type": "attach", "activeSessionId": active, "resumeCursor": cursor})).await;
    assert_eq!(complete["data"]["replay"]["status"], "complete");

    let older = client
        .request(json!({"type": "attach", "activeSessionId": active,
            "resumeCursor": {"generation": cursor["generation"], "sequence": 1}}))
        .await;
    assert_eq!(older["data"]["replay"]["status"], "unavailable");
    assert_eq!(older["data"]["replay"]["reason"], "event_replay_not_available");

    let other_gen = client
        .request(json!({"type": "attach", "activeSessionId": active,
            "resumeCursor": {"generation": "other", "sequence": last}}))
        .await;
    assert_eq!(other_gen["data"]["replay"]["status"], "unavailable");
    assert_eq!(other_gen["data"]["replay"]["reason"], "event_generation_changed");
    fake.stop();
}
