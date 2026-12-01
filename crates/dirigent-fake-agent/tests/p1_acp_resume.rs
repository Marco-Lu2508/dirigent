//! CV-11 acceptance tests: resuming an agent session with `session/resume`, `session/load` (replay muted) or neither.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_acp::{AcpSession, ResumeOutcome, ResumeVia};
use serde_json::{Value, json};
use support::acp::{drain, fake_agent_config, message_text, scenario, within, write_scenario};

/// Starts resuming `id` against a scenario, returns the session, the events of the start, and the `{resumed}` text.
async fn resume(script: &std::path::Path, id: &str) -> (AcpSession, Vec<dirigent_acp::AcpEvent>, String) {
    let dir = tempfile::tempdir().unwrap();
    let config = fake_agent_config(dir.path(), Some(script));
    let (session, mut rx) = AcpSession::start_resuming(config, id).await.expect("starts");
    let start_events = drain(&mut rx).await;
    session.prompt("go".to_owned()).await.unwrap();
    let text = message_text(&drain(&mut rx).await);
    (session, start_events, text)
}

fn scenario_with(dir: &std::path::Path, caps: &Value, fail_resume: bool) -> std::path::PathBuf {
    write_scenario(
        dir,
        "resume.json",
        &json!({
            "chunk_delay_ms": 0,
            "capabilities": caps,
            "fail_resume": fail_resume,
            "history": [{"role": "user", "text": "earlier question"}, {"role": "agent", "text": "earlier answer"}],
            "prompts": [{"steps": [{"message": "{resumed}"}, {"end": "end_turn"}]}]
        }),
    )
}

/// Test 6: `session/resume` is used when announced.
#[tokio::test]
async fn t6_resume() {
    within(async {
        let (session, events, text) = resume(&scenario("p1_resume.json"), "old-1").await;
        assert_eq!(text, "resume:old-1");
        assert_eq!(session.resume_outcome(), Some(ResumeOutcome::Restored { via: ResumeVia::Resume }));
        assert_eq!(session.agent_session_id(), "old-1");
        assert!(events.is_empty(), "{events:?}");
        session.shutdown().await;
    })
    .await;
}

/// Test 7: with load only, the history replay is dropped.
#[tokio::test]
async fn t7_load_mutes_replay() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let path = scenario_with(dir.path(), &json!({"load_session": true}), false);
        let (session, events, text) = resume(&path, "old-2").await;
        assert_eq!(text, "load:old-2");
        assert!(events.is_empty(), "replay must not reach the consumer: {events:?}");
        assert_eq!(session.resume_outcome(), Some(ResumeOutcome::Restored { via: ResumeVia::Load }));
        assert_eq!(session.agent_session_id(), "old-2");
        session.shutdown().await;
    })
    .await;
}

/// Test 8: with neither capability a new session starts.
#[tokio::test]
async fn t8_neither_capability() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let path = scenario_with(dir.path(), &json!({}), false);
        let (session, _events, text) = resume(&path, "old-3").await;
        assert_eq!(text, "new");
        assert!(matches!(session.resume_outcome(), Some(ResumeOutcome::Fresh { .. })));
        assert_ne!(session.agent_session_id(), "old-3");
        assert!(session.agent_session_id().starts_with("sess-"));
        session.shutdown().await;
    })
    .await;
}

/// Test 9: a failing resume falls back to `session/new` with the agent's message as the reason.
#[tokio::test]
async fn t9_fail_resume_falls_back() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let path = scenario_with(dir.path(), &json!({"resume": true, "load_session": true}), true);
        let (session, _events, text) = resume(&path, "old-4").await;
        assert_eq!(text, "new");
        match session.resume_outcome() {
            Some(ResumeOutcome::Fresh { reason }) => assert!(reason.contains("resume failed"), "{reason}"),
            other => panic!("expected Fresh, got {other:?}"),
        }
        assert_ne!(session.agent_session_id(), "old-4");
        session.shutdown().await;
    })
    .await;
}

/// A plain start has no resume outcome.
#[tokio::test]
async fn plain_start_has_no_outcome() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, _rx) = AcpSession::start(fake_agent_config(dir.path(), None)).await.unwrap();
        assert_eq!(session.resume_outcome(), None);
        session.shutdown().await;
    })
    .await;
}
