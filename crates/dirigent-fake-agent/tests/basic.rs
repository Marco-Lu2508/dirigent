//! Acceptance tests a1, a2 and a8: handshake, echo default and scenario matching.

mod support;

use serde_json::json;
use support::{FakeAgent, message_text, prompt, scenario_path, start_session};

/// a1: `initialize` answers with protocol version 1 and `session/new` returns a session id.
#[test]
fn a1_initialize_and_session_new() {
    let mut agent = FakeAgent::spawn(None);
    let session = start_session(&mut agent);
    assert!(!session.is_empty(), "sessionId must not be empty");
}

/// a2: without a script, a prompt is echoed as agent message chunks and the turn ends with `end_turn`.
#[test]
fn a2_echo_default_streams_prompt_and_ends_turn() {
    let mut agent = FakeAgent::spawn(None);
    let session = start_session(&mut agent);
    let (result, updates) = prompt(&mut agent, &session, "hello");
    assert_eq!(message_text(&updates), "hello");
    assert!(
        updates.iter().all(|m| m.get("method") == Some(&json!("session/update"))),
        "unexpected message in {updates:?}"
    );
    assert_eq!(result["stopReason"], json!("end_turn"));
}

/// a8: the first entry whose `match` is a substring of the prompt wins; an entry without `match` always matches.
#[test]
fn a8_first_matching_entry_wins_and_default_entry_matches_all() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("matching.json")));
    let session = start_session(&mut agent);

    let (_, both) = prompt(&mut agent, &session, "apple and banana");
    assert_eq!(message_text(&both), "A", "first entry (apple) must win");

    let (_, banana) = prompt(&mut agent, &session, "just banana");
    assert_eq!(message_text(&banana), "B");

    let (_, other) = prompt(&mut agent, &session, "cherry");
    assert_eq!(message_text(&other), "default", "entry without match must always match");
}
