//! PFM5: the session limits, the start check, the closed tool set, the confirmation gate and the fake provider.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Duration;

use dirigent_types::RealtimeSettings;
use dirigent_voice::realtime::fake::FakeProvider;
use dirigent_voice::realtime::{
    Answer, Confirmations, EndReason, Limits, ProviderEvent, RealtimeProvider, SessionParams, StartError,
    Tool, ToolError, Wake, check_start, next_wake,
};
use dirigent_voice::remote::ApiKey;
use serde_json::json;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn limits() -> Limits {
    Limits { idle: secs(600), max: secs(1800) }
}

fn allow() -> RealtimeSettings {
    RealtimeSettings { models: vec!["m1".into()], voices: vec!["v1".into()], ..RealtimeSettings::default() }
}

#[test]
fn idle_limit_is_reached_at_600_and_not_at_599() {
    assert_eq!(next_wake(secs(599), secs(0), secs(0), limits()), Wake::In(secs(1)));
    assert_eq!(next_wake(secs(600), secs(0), secs(0), limits()), Wake::Expired(EndReason::IdleTimeout));
}

#[test]
fn activity_moves_the_idle_deadline() {
    assert_eq!(next_wake(secs(700), secs(200), secs(0), limits()), Wake::In(secs(100)));
}

#[test]
fn hard_maximum_wins_over_idle_and_is_exact() {
    assert_eq!(next_wake(secs(1799), secs(1700), secs(0), limits()), Wake::In(secs(1)));
    assert_eq!(next_wake(secs(1800), secs(1700), secs(0), limits()), Wake::Expired(EndReason::MaxDuration));
    assert_eq!(next_wake(secs(1800), secs(0), secs(0), limits()), Wake::Expired(EndReason::MaxDuration));
}

#[test]
fn limits_come_from_the_settings() {
    let settings =
        RealtimeSettings { idle_timeout_secs: 12, max_session_secs: 34, ..RealtimeSettings::default() };
    assert_eq!(Limits::from_settings(&settings), Limits { idle: secs(12), max: secs(34) });
}

#[test]
fn start_accepts_only_listed_model_and_voice() {
    assert_eq!(
        check_start(&allow(), "m1", "v1"),
        Ok(SessionParams { model: "m1".into(), voice: "v1".into() })
    );
    assert_eq!(check_start(&allow(), "m2", "v1"), Err(StartError::ModelNotAllowed));
    assert_eq!(check_start(&allow(), "m1", "v2"), Err(StartError::VoiceNotAllowed));
    assert_eq!(check_start(&RealtimeSettings::default(), "m1", "v1"), Err(StartError::ModelNotAllowed));
}

#[test]
fn only_the_three_tools_parse() {
    assert!(matches!(
        Tool::parse("search_sessions", &json!({"query": "x"})),
        Ok(Tool::SearchSessions { .. })
    ));
    assert!(matches!(Tool::parse("discuss_task", &json!({"task_id": "t"})), Ok(Tool::DiscussTask { .. })));
    let start = Tool::parse("start_task", &json!({"agent_id": "a", "prompt": "p"})).unwrap();
    assert!(start.needs_confirm());
    assert!(!Tool::parse("search_sessions", &json!({"query": "x"})).unwrap().needs_confirm());
    assert_eq!(Tool::parse("delete_project", &json!({})), Err(ToolError::Unknown));
    assert_eq!(ToolError::Unknown.code(), "unknown_tool");
    assert_eq!(Tool::parse("search_sessions", &json!({})), Err(ToolError::BadArgs));
    assert_eq!(Tool::parse("start_task", &json!({"agent_id": "a", "prompt": "  "})), Err(ToolError::BadArgs));
}

#[test]
fn a_call_runs_only_after_a_yes_and_only_once() {
    let tool = Tool::StartTask { agent_id: "a".into(), prompt: "p".into() };
    let mut gate = Confirmations::new();
    assert!(gate.submit("c1", tool.clone()));
    assert!(!gate.submit("c1", tool.clone()), "the same id cannot be pending twice");
    assert_eq!(gate.answer("c1", true), Answer::Run(tool.clone()));
    assert_eq!(gate.answer("c1", true), Answer::Unknown, "a second answer finds nothing");
    assert!(gate.submit("c2", tool));
    assert_eq!(gate.answer("c2", false), Answer::Refused);
    assert!(gate.is_empty());
}

#[test]
fn the_gate_holds_a_bounded_number_of_calls() {
    let tool = Tool::StartTask { agent_id: "a".into(), prompt: "p".into() };
    let mut gate = Confirmations::new();
    for n in 0..8 {
        assert!(gate.submit(&format!("c{n}"), tool.clone()));
    }
    assert!(!gate.submit("c8", tool));
    assert_eq!(gate.len(), 8);
}

#[tokio::test]
async fn the_fake_provider_records_what_it_gets_and_scripts_what_it_sends() {
    let (provider, handle) = FakeProvider::new();
    let params = SessionParams { model: "m1".into(), voice: "v1".into() };
    let mut link = provider.connect(&params, &ApiKey::new("fake-key-value")).await.expect("connect");
    assert_eq!(handle.key_seen().as_deref(), Some("fake-key-value"));
    assert_eq!(handle.params_seen(), Some(params.clone()));
    link.tx.send_audio(vec![1, 2, 3, 4]).await.expect("audio");
    link.tx.send_tool_result("c", json!({"ok": true})).await.expect("result");
    assert_eq!(handle.audio_received(), vec![vec![1, 2, 3, 4]]);
    assert_eq!(handle.results_received(), vec![("c".to_owned(), json!({"ok": true}))]);
    handle.push(ProviderEvent::Audio(vec![9, 9]));
    assert_eq!(link.rx.next().await, Some(ProviderEvent::Audio(vec![9, 9])));
    handle.push(ProviderEvent::Closed);
    assert_eq!(link.rx.next().await, Some(ProviderEvent::Closed));
    assert_eq!(link.rx.next().await, None);
    link.tx.close().await;
    assert!(handle.closed());
    assert!(provider.connect(&params, &ApiKey::new("k")).await.is_err(), "one connection per fake");
}
