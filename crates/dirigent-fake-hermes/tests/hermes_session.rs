//! HM-H5 acceptance test 8 (the parts after H0): resume, steering, sub-agents and the controls this driver does not
//! offer, against the fake Hermes and the fake agent.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod driver_support;

use std::time::Duration;

use dirigent_drivers::{DriverError, SessionCommand};
use dirigent_types::{
    AgentBinding, ControlValue, NoticeLevel, PromptInput, SessionEventKind, SessionState, SteerMode,
    StopReason, SubagentAction, SubagentStatus, TranscriptItem,
};
use driver_support::{Fixture, agent_text, is_state, notices, prompt, scenario, until, write_scenario};
use serde_json::json;
use tokio::sync::oneshot;

fn binding(id: &str) -> AgentBinding {
    AgentBinding { agent_session_id: id.to_owned(), ..AgentBinding::default() }
}

/// Resume replays the history before the single `Info` notice and `Idle`; a Hermes that cannot load the session
/// starts fresh with a `Warning` instead.
#[tokio::test]
async fn h5_8_resume_replays_history_before_idle() {
    let fx = Fixture::new(&[], false);
    let mut params = fx.params(None, &scenario("hermes-load.json"));
    params.resume = Some(binding("sess-1"));
    let mut handle = dirigent_drivers::AgentDriver::start_session(&fx.driver, params).await.unwrap();
    let events = until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    let first_user = events
        .iter()
        .position(|e| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. }) if text == "earlier question"))
        .expect("the replayed user message arrives");
    // Hermes' own replay holds notices too; the driver's single notice is the last item before `Idle`.
    let restored = |e: &SessionEventKind| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::Notice { text, .. }) if text == "Hermes restored the session.");
    let notice_at = events.iter().position(restored).expect("restore notice");
    assert!(first_user < notice_at, "history comes before the notice: {events:?}");
    assert_eq!(notice_at, events.len() - 2, "the notice is the last thing before Idle");
    assert_eq!(events.iter().filter(|e| restored(e)).count(), 1);
    assert!(agent_text(&events).contains("Earlier answer."));
    handle.commands.send(SessionCommand::Close).await.unwrap();

    // The basic scenario does not support `session/load`: the session starts with a fresh context and says so.
    let mut params = fx.params(None, &scenario("hermes-basic.json"));
    params.resume = Some(binding("sess-1"));
    let mut fresh = dirigent_drivers::AgentDriver::start_session(&fx.driver, params).await.unwrap();
    let events = until(&mut fresh, |e| is_state(e, &SessionState::Idle)).await;
    let all = notices(&events);
    assert_eq!(all.len(), 1, "{events:?}");
    assert_eq!(all[0].0, NoticeLevel::Warning);
    fresh.commands.send(SessionCommand::Close).await.unwrap();
}

/// A control the agent does not report is refused and questions are `Unsupported`, never faked; plain prompts during a turn get `Busy`.
#[tokio::test]
async fn h5_8_unsupported_controls_and_busy_prompts() {
    let fx = Fixture::new(&[], false);
    let slow = write_scenario(
        fx.cwd.path(),
        "busy.json",
        &json!({"chunk_delay_ms": 0, "prompts": [{"steps": [{"sleep_ms": 400}, {"message": "done"}, {"end": "end_turn"}]}]}),
    );
    let mut handle = fx.start(None, &slow).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    let (reply, answer) = oneshot::channel();
    let command = SessionCommand::SetControl {
        control_id: "model".into(),
        value: ControlValue::Select("x".into()),
        reply,
    };
    handle.commands.send(command).await.unwrap();
    // The agent of this scenario reports no controls: the driver refuses instead of pretending (the controls Hermes
    // does report are covered in `hermes_controls.rs`).
    assert!(matches!(answer.await.unwrap(), Err(DriverError::Rejected(_))));

    // Questions need `elicitation/create`, which the client does not offer.
    let (reply, answer) = oneshot::channel();
    let question = SessionCommand::AnswerQuestion {
        request_id: dirigent_types::QuestionId::new("q"),
        answer: dirigent_types::QuestionResolution::Declined,
        reply,
    };
    handle.commands.send(question).await.unwrap();
    assert!(matches!(answer.await.unwrap(), Err(DriverError::Unsupported(_))));

    // Steer without a turn: the server sends a prompt instead.
    let (reply, answer) = oneshot::channel();
    handle.commands.send(SessionCommand::Steer { input: PromptInput::text("nudge"), reply }).await.unwrap();
    assert_eq!(answer.await.unwrap(), Err(DriverError::NoActiveTurn));

    prompt(&handle, "work").await.unwrap();
    assert_eq!(prompt(&handle, "again").await, Err(DriverError::Busy));
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// A steer during a turn gets Hermes' reply while the turn goes on.
#[tokio::test]
async fn h5_8_steer_during_a_turn_gets_hermes_reply() {
    let fx = Fixture::new(&[], false);
    let script = write_scenario(
        fx.cwd.path(),
        "steer.json",
        &json!({"chunk_delay_ms": 0, "prompts": [
            {"match": "/steer", "steps": [{"message": "Steering applied."}, {"end": "end_turn"}]},
            {"match": "work", "steps": [{"sleep_ms": 1500}, {"message": "finished"}, {"end": "end_turn"}]}]}),
    );
    let mut handle = fx.start(None, &script).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&handle, "work").await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Running)).await;
    let (reply, answer) = oneshot::channel();
    handle.commands.send(SessionCommand::Steer { input: PromptInput::text("go left"), reply }).await.unwrap();
    assert_eq!(answer.await.unwrap(), Ok(SteerMode::Steered));
    let events = until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    let text = agent_text(&events);
    assert!(text.contains("Steering applied.") && text.contains("finished"), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. }) if text == "go left")));
    assert_eq!(events.iter().filter(|e| matches!(e, SessionEventKind::TurnEnded { .. })).count(), 1);
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// A steer that races the end of the turn is run by Hermes as a turn of its own and reported like a prompt.
#[tokio::test]
async fn h5_8_steer_racing_the_turn_end_runs_as_a_turn() {
    let fx = Fixture::new(&[], false);
    let script = write_scenario(
        fx.cwd.path(),
        "race.json",
        &json!({"chunk_delay_ms": 0, "prompts": [
            {"match": "/steer", "steps": [{"sleep_ms": 800}, {"message": "ran as a turn"}, {"end": "end_turn"}]},
            {"match": "work", "steps": [{"sleep_ms": 250}, {"message": "finished"}, {"end": "end_turn"}]}]}),
    );
    let mut handle = fx.start(None, &script).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&handle, "work").await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Running)).await;
    let (reply, answer) = oneshot::channel();
    handle.commands.send(SessionCommand::Steer { input: PromptInput::text("late"), reply }).await.unwrap();
    assert_eq!(answer.await.unwrap(), Ok(SteerMode::SentAsPrompt));
    let events = until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    let ends = events
        .iter()
        .filter(|e| matches!(e, SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }))
        .count();
    assert_eq!(ends, 2, "the turn ends, then the steer message ends as a turn of its own: {events:?}");
    let running_between =
        events.iter().skip_while(|e| !matches!(e, SessionEventKind::TurnEnded { .. })).nth(1);
    assert_eq!(running_between, Some(&SessionEventKind::StateChanged(SessionState::Running)));
    assert!(agent_text(&events).contains("ran as a turn"));
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// Sub-agent rows from the gateway arrive as `SubagentsUpdated`; steer and interrupt reach the gateway.
#[tokio::test]
async fn h5_8_subagents_are_polled_and_controlled() {
    let fx = Fixture::new(&[], false);
    let _gateway = driver_support::start_gateway(fx.home.path());
    std::fs::write(
        fx.home.path().join("subagents.json"),
        json!({"subagents": [{"subagent_id": "sa-1", "goal": "survey the repo", "status": "running",
            "tool_count": 2, "last_tool": "read_file", "accepting_steer": true, "child_session_id": "child-1"}]})
        .to_string(),
    )
    .unwrap();
    let script = write_scenario(
        fx.cwd.path(),
        "sub.json",
        &json!({"chunk_delay_ms": 0, "prompts": [{"steps": [{"sleep_ms": 2500}, {"message": "done"}, {"end": "end_turn"}]}]}),
    );
    let mut handle = fx.start(None, &script).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&handle, "delegate").await.unwrap();
    let events = until(&mut handle, |e| matches!(e, SessionEventKind::SubagentsUpdated { .. })).await;
    let Some(SessionEventKind::SubagentsUpdated { changed, removed, resync }) = events.last() else {
        unreachable!()
    };
    assert!(removed.is_empty() && !resync);
    assert_eq!((changed[0].id.as_str(), changed[0].status), ("sa-1", SubagentStatus::Running));
    assert_eq!(changed[0].goal.as_deref(), Some("survey the repo"));
    assert!(changed[0].accepting_steer);

    for action in [SubagentAction::Steer { text: "look at tests".into() }, SubagentAction::Cancel] {
        let (reply, answer) = oneshot::channel();
        handle
            .commands
            .send(SessionCommand::Subagent { subagent_id: "sa-1".into(), action, reply })
            .await
            .unwrap();
        answer.await.unwrap().unwrap();
    }
    let log = std::fs::read_to_string(fx.home.path().join("subagent-actions.log")).unwrap();
    let lines: Vec<serde_json::Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["method"], "subagent.steer");
    assert_eq!(lines[0]["params"]["text"], "look at tests");
    assert_eq!(lines[0]["params"]["subagent_id"], "sa-1");
    assert_eq!(lines[1]["method"], "subagent.interrupt");

    // The child is gone from the list: it stays in the tree as done.
    std::fs::write(fx.home.path().join("subagents.json"), json!({"subagents": []}).to_string()).unwrap();
    let events = until(&mut handle, |e| matches!(e, SessionEventKind::SubagentsUpdated { .. })).await;
    let Some(SessionEventKind::SubagentsUpdated { changed, .. }) = events.last() else { unreachable!() };
    assert_eq!(changed[0].status, SubagentStatus::Done);
    let (reply, answer) = oneshot::channel();
    let action = SubagentAction::Delete;
    handle
        .commands
        .send(SessionCommand::Subagent { subagent_id: "sa-1".into(), action, reply })
        .await
        .unwrap();
    assert!(matches!(answer.await.unwrap(), Err(DriverError::Unsupported(_))));
    handle.commands.send(SessionCommand::Close).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
}
