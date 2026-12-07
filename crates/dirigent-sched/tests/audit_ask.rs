//! `record_defaulted` writes a `defaulted` audit entry without the question text (P3, `CO2b`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_sched::audit_ask::{DefaultCause, record_defaulted};
use dirigent_store::Store;
use dirigent_types::{Actor, SessionId};
use rusqlite::Connection;
use serde_json::Value;

fn rows(path: &std::path::Path) -> Vec<(String, String, String, Value)> {
    let conn = Connection::open(path).expect("open raw");
    let mut stmt = conn
        .prepare("SELECT action, actor_kind, subject_id, payload_json FROM orch_audit ORDER BY seq")
        .expect("prepare");
    stmt.query_map([], |row| {
        let payload: String = row.get(3)?;
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, serde_json::from_str(&payload).expect("json")))
    })
    .expect("query")
    .map(|row| row.expect("row"))
    .collect()
}

#[test]
fn a_policy_default_is_audited_without_the_question() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("store.db");
    let store = Store::open(&path).expect("store");
    let seq = record_defaulted(
        &store,
        Actor::Session(SessionId::new("s1")),
        "q1",
        DefaultCause::PolicyDefault,
        Some("main"),
    )
    .expect("record");
    assert_eq!(seq, 1);
    let entries = rows(&path);
    assert_eq!(entries.len(), 1);
    let (action, actor, subject, payload) = &entries[0];
    assert_eq!((action.as_str(), actor.as_str(), subject.as_str()), ("defaulted", "session", "q1"));
    assert_eq!(payload["kind"], "defaulted");
    assert_eq!(payload["cause"], "policy_default");
    assert_eq!(payload["option"], "main");
    let text = payload.to_string();
    assert!(!text.contains("message") && !text.contains("question"), "{text}");
}

#[test]
fn a_timeout_is_audited_and_an_oversized_option_is_cut() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("store.db");
    let store = Store::open(&path).expect("store");
    record_defaulted(&store, Actor::System, "q2", DefaultCause::Timeout, None).expect("timeout");
    let long = "x".repeat(500);
    record_defaulted(&store, Actor::System, "q3", DefaultCause::PolicyDefault, Some(&long)).expect("long");
    let entries = rows(&path);
    assert_eq!(entries[0].3["cause"], "timeout");
    assert_eq!(entries[0].3["option"], Value::Null);
    assert_eq!(entries[1].3["option"].as_str().map(str::len), Some(64));
}
