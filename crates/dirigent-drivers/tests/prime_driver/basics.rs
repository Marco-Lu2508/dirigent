//! Tests 1–5 and 19: handshake, the S1 turn, prompt and steer rules, cancel, close, no stop command.

use dirigent_drivers::{DriverError, SessionCommand, StartSession};
use dirigent_fake_prime::Scenario;
use dirigent_types::{
    NoticeLevel, PromptInput, SessionEventKind, SessionState, SteerMode, StopReason, TranscriptItem,
};

use crate::support::{rig, scenario, turn};

/// A short description of an event, for golden lists.
fn describe(event: &SessionEventKind) -> String {
    match event {
        SessionEventKind::StateChanged(state) => format!("state:{state:?}"),
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. }) => format!("user:{text}"),
        SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)) => format!("tool:{}", call.id.as_str()),
        SessionEventKind::ItemAdded(item) => format!("item:{item:?}"),
        SessionEventKind::AgentMessageChunk { text, .. } => format!("chunk:{text}"),
        SessionEventKind::ToolCallUpdated(update) => {
            format!("tool-update:{}:{:?}", update.id.as_str(), update.status)
        }
        SessionEventKind::TurnEnded { stop_reason } => format!("turn-ended:{stop_reason:?}"),
        SessionEventKind::AgentBound(_) => "bound".to_owned(),
        other => format!("other:{other:?}"),
    }
}

/// 1. Handshake: `Starting`, `AgentBound` with the fake's worker id, then `Idle`. `create` is resident and
///    unnamed, and its `launchEnv` keeps the session's variables but no `DIRIGENT_*` or `PRIME_AGENT_INTERNAL_*`.
#[tokio::test]
async fn handshake_binds_a_resident_unnamed_session() {
    let rig = rig(Scenario::default());
    let mut params = StartSession::new(rig.cwd.path());
    params.env = vec![
        ("FOO".to_owned(), "bar".to_owned()),
        ("DIRIGENT_TOKEN".to_owned(), "secret".to_owned()),
        ("PRIME_AGENT_INTERNAL_WORKER".to_owned(), "1".to_owned()),
    ];
    let mut session = rig.start_with(params).await;
    session.until_state(&SessionState::Idle).await;
    let order: Vec<String> = session
        .log
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::StateChanged(state) => Some(format!("{state:?}")),
            SessionEventKind::AgentBound(b) => {
                Some(format!("bound:{}", b.handle.clone().unwrap_or_default()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(order, ["Starting", "bound:000000000001", "Idle"]);
    assert_eq!(session.handle.agent_session_id.as_deref(), Some("00000000-0000-7000-8000-000000000001"));
    let create = &rig.received("create")[0];
    assert_eq!(create["lifecycle"], "resident");
    assert!(create.get("name").is_none(), "no name: {create}");
    let env = create["launchEnv"].as_object().expect("launchEnv");
    assert_eq!(env["FOO"], "bar");
    assert!(
        !env.keys().any(|k| k.starts_with("DIRIGENT_") || k.starts_with("PRIME_AGENT_INTERNAL_")),
        "filtered env: {env:?}"
    );
    assert!(session.handle.capabilities.heartbeats && session.handle.capabilities.set_model);
    rig.finish();
}

/// 2. The recorded S1 turn gives the golden event list: our user message first, `TurnEnded` then `Idle` last.
#[tokio::test]
async fn s1_turn_matches_the_golden_events() {
    let rig = rig(Scenario::default());
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session.fresh();
    session.prompt("hello").await.expect("prompt accepted");
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    session.until_state(&SessionState::Idle).await;
    let got: Vec<String> = session.fresh().iter().map(describe).collect();
    let golden = [
        "user:hello",
        "state:Running",
        "chunk:first answer",
        "tool:call-1",
        "tool-update:call-1:Some(Completed)",
        "bound",
        "turn-ended:EndTurn",
        "state:Idle",
    ];
    assert_eq!(got, golden);
    rig.finish();
}

/// 3. A prompt while `Running` is `Busy`; steering a running turn sends `requireBusy: true` and answers
///    `Steered`; steering an idle session is `NoActiveTurn` (the contract's name for the plan's `Rejected`).
#[tokio::test]
async fn prompt_and_steer_rules() {
    let rig = rig(scenario(vec![turn("one", 1000, 800), turn("two", 2000, 0)]));
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session.prompt("first").await.expect("first prompt");
    assert_eq!(session.prompt("second").await, Err(DriverError::Busy));
    let input = PromptInput::text("nudge");
    let mode = session.ask(|reply| SessionCommand::Steer { input, reply }).await;
    assert_eq!(mode, Ok(SteerMode::Steered));
    let steer = &rig.received("steer")[0];
    assert_eq!(steer["requireBusy"], true);
    assert_eq!(steer["message"], "nudge");
    for _ in 0..2 {
        session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
        session.until_state(&SessionState::Idle).await;
    }
    let users: Vec<String> = session
        .log
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(users, ["first", "nudge"], "the steered echo is not shown twice");
    let input = PromptInput::text("late");
    let idle = session.ask(|reply| SessionCommand::Steer { input, reply }).await;
    assert_eq!(idle, Err(DriverError::NoActiveTurn));
    assert_eq!(rig.received("steer").len(), 1, "nothing is sent for an idle steer");
    rig.finish();
}

/// 4. `Cancel` ends the turn as `Cancelled`; the next prompt carries `streamingBehavior: followUp` and is accepted.
#[tokio::test]
async fn cancel_then_prompt_again() {
    let rig = rig(scenario(vec![turn("slow", 1000, 3000), turn("after", 2000, 0)]));
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session.prompt("go").await.expect("prompt");
    let (reply, answer) = tokio::sync::oneshot::channel();
    session.send(SessionCommand::Cancel { reply }).await;
    assert_eq!(answer.await.expect("cancel is answered"), Ok(()), "the cancel really cancelled the turn");
    let ended = session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    assert_eq!(ended, SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled });
    session.until_state(&SessionState::Idle).await;
    assert_eq!(rig.received("abort").len(), 1);
    session.prompt("again").await.expect("accepted after abort");
    let last = rig.received("prompt").pop().unwrap();
    assert_eq!(last["streamingBehavior"], "followUp");
    let ended = session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    assert_eq!(ended, SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn });
    rig.finish();
}

/// 5. `Close` sends `kill`, then `StateChanged(Closed)` and `Closed`, and the channel ends.
#[tokio::test]
async fn close_kills_and_ends_the_channel() {
    let rig = rig(Scenario::default());
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session.fresh();
    session.send(SessionCommand::Close).await;
    let rest = session.drain_to_end().await;
    let tail: Vec<String> = rest.iter().skip(rest.len() - 2).map(describe).collect();
    assert_eq!(tail, ["state:Closed", "other:Closed"]);
    let kills = rig.received("kill");
    assert_eq!(kills.len(), 1);
    assert_eq!(kills[0]["activeSessionId"], "000000000001");
    rig.finish();
}

/// 19. A whole session life (turn, reconnect, close) never sends the daemon stop command; `finish` checks every
///     other test the same way.
#[tokio::test]
async fn never_sends_the_daemon_stop_command() {
    let rig = rig(Scenario::default());
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session.prompt("hello").await.expect("prompt");
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    rig.fake.fault(dirigent_fake_prime::Fault::DropConnections).await;
    session
        .until(|e| {
            matches!(
                e,
                SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Warning, .. })
            )
        })
        .await;
    // Nothing was missed, so the re-attach is silent; wait for it on the fake's side.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while rig.received("attach").len() < 2 {
        assert!(std::time::Instant::now() < deadline, "no re-attach");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    session.send(SessionCommand::Close).await;
    session.drain_to_end().await;
    assert!(rig.fake.received().len() > 5, "the suite exercised the daemon");
    rig.finish();
}
