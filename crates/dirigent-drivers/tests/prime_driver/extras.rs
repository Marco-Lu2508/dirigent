//! Tests 11–16 and 18: model and reasoning, compaction, goals, heartbeats, sub-agents, daemon-wide events,
//! export.

use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse, DriverError, SessionCommand};
use dirigent_fake_prime::Scenario;
use dirigent_types::{
    AgentEventKind, CompactionStatus, ControlValue, ExportFormat, ExtensionCommand, ExtensionResult,
    GoalCommand, HeartbeatCommand, ScheduleDelivery, ScheduleStatus, SessionEventKind, SessionState,
    SubagentAction, TranscriptItem,
};
use serde_json::{Value, json};

use crate::support::{Rig, Session, rig, scenario, turn};

async fn idle_session(rig: &Rig) -> Session {
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session
}

fn compaction(event: &SessionEventKind, status: CompactionStatus) -> bool {
    matches!(event, SessionEventKind::ItemAdded(TranscriptItem::Compaction(c)) if c.status == status)
}

/// 11. A model of an unauthenticated provider is `AuthRequired { provider }`; a reasoning level is accepted and
///     the new value arrives as `ControlsChanged`.
#[tokio::test]
async fn model_needs_login_and_reasoning_changes_controls() {
    let rig =
        rig(Scenario { unauthenticated_providers: vec!["anthropic".to_owned()], ..Scenario::default() });
    let mut session = idle_session(&rig).await;
    let value = ControlValue::Select("anthropic/claude-x".to_owned());
    let model = session
        .ask(|reply| SessionCommand::SetControl { control_id: "model".to_owned(), value, reply })
        .await;
    assert_eq!(
        model,
        Err(DriverError::AuthRequired { methods: Vec::new(), provider: Some("anthropic".to_owned()) })
    );
    let set = &rig.received("set_model")[0];
    assert_eq!((set["provider"].as_str(), set["modelId"].as_str()), (Some("anthropic"), Some("claude-x")));
    let value = ControlValue::Select("high".to_owned());
    let reasoning = session
        .ask(|reply| SessionCommand::SetControl { control_id: "reasoning".to_owned(), value, reply })
        .await;
    assert_eq!(reasoning, Ok(()));
    session
        .until(|e| {
            matches!(e, SessionEventKind::ControlsChanged(c)
                if c.get("reasoning").is_some_and(|o| o.value == ControlValue::Select("high".to_owned())))
        })
        .await;
    assert_eq!(rig.received("set_thinking_level")[0]["level"], "high");
    rig.finish();
}

/// The turn the fake plays for a `/goal` prompt: the goal becomes active with its budget.
fn goal_turn() -> Vec<Value> {
    let goal = json!({"active": true, "status": "active", "objective": "X", "tokenBudget": 5000, "tokensUsed": 0,
        "timeUsedSeconds": 0, "continuationsUsed": 0});
    let mut events = turn("goal set", 1000, 0);
    events.insert(3, json!({"type": "goal_update", "goal": goal}));
    events
}

/// 13. A goal is sent as `/goal --budget 5000 X` (with `followUp`), and `GoalUpdated` follows.
/// 12. `Compact` gives an in-progress and a completed `Compaction` item; with the goal active, an agent-initiated
///     turn follows (`Running`, `TurnEnded`, `Idle`) without another prompt.
#[tokio::test]
async fn goal_then_compaction_with_continuation() {
    let rig = rig(scenario(vec![goal_turn()]));
    let mut session = idle_session(&rig).await;
    let command =
        ExtensionCommand::Goal(GoalCommand::Set { objective: "X".to_owned(), token_budget: Some(5000) });
    let done = session.ask(|reply| SessionCommand::Extension { command, reply }).await;
    assert_eq!(done, Ok(ExtensionResult::Done));
    let prompt = &rig.received("prompt")[0];
    assert_eq!(prompt["message"], "/goal --budget 5000 X");
    assert_eq!(prompt["streamingBehavior"], "followUp");
    let goal = session.until(|e| matches!(e, SessionEventKind::GoalUpdated(Some(_)))).await;
    let SessionEventKind::GoalUpdated(Some(goal)) = goal else { unreachable!() };
    assert_eq!((goal.objective.as_str(), goal.token_budget), ("X", Some(5000)));
    session.until_state(&SessionState::Idle).await;
    session.fresh();

    let instructions = Some("keep it short".to_owned());
    let compact = session.ask(|reply| SessionCommand::Compact { instructions, reply }).await;
    assert_eq!(compact, Ok(()));
    assert_eq!(rig.received("compact")[0]["customInstructions"], "keep it short");
    session.until(|e| compaction(e, CompactionStatus::InProgress)).await;
    session.until(|e| compaction(e, CompactionStatus::Completed)).await;
    session.until_state(&SessionState::Running).await;
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    session.until_state(&SessionState::Idle).await;
    assert_eq!(rig.received("prompt").len(), 1, "the continuation needs no prompt");
    rig.finish();
}

/// 14. Heartbeat set, pause and clear send the matching commands and report the job, then paused, then none.
#[tokio::test]
async fn heartbeat_set_pause_clear() {
    let rig = rig(Scenario::default());
    let mut session = idle_session(&rig).await;
    let commands = [
        HeartbeatCommand::Set {
            schedule: "every 30m".to_owned(),
            prompt: "check".to_owned(),
            delivery: ScheduleDelivery::Steer,
        },
        HeartbeatCommand::Pause,
        HeartbeatCommand::Clear,
    ];
    let mut reported = Vec::new();
    for heartbeat in commands {
        let command = ExtensionCommand::Heartbeat(heartbeat);
        let result = session.ask(|reply| SessionCommand::Extension { command, reply }).await;
        assert_eq!(result, Ok(ExtensionResult::Done));
        let SessionEventKind::HeartbeatUpdated(job) =
            session.until(|e| matches!(e, SessionEventKind::HeartbeatUpdated(_))).await
        else {
            unreachable!()
        };
        reported.push(job.map(|j| (j.schedule, j.prompt, j.status)));
    }
    assert_eq!(
        reported,
        [
            Some(("every 30m".to_owned(), "check".to_owned(), ScheduleStatus::Active)),
            Some(("every 30m".to_owned(), "check".to_owned(), ScheduleStatus::Paused)),
            None,
        ]
    );
    assert_eq!(rig.received("heartbeat_set")[0]["deliveryMode"], "steer");
    let actions: Vec<Value> = rig.received("heartbeat_update").iter().map(|c| c["action"].clone()).collect();
    assert_eq!(actions, [json!("pause"), json!("clear")]);
    let command = ExtensionCommand::Heartbeat(HeartbeatCommand::Get);
    let get = session.ask(|reply| SessionCommand::Extension { command, reply }).await;
    assert_eq!(get, Ok(ExtensionResult::Heartbeat(None)));
    rig.finish();
}

/// 15. The family scenario gives three sub-agent upserts with the right parents; deleting one removes it.
#[tokio::test]
async fn subagent_family_and_delete() {
    let child = |id: &str, parent: Option<&str>| {
        json!({"id": id, "activeSessionId": format!("w-{id}"), "label": id, "status": "running", "durationMs": 5,
            "parentId": parent})
    };
    let family = vec![child("c1", None), child("c2", Some("c1")), child("c3", Some("c2"))];
    let rig = rig(Scenario { family, ..Scenario::default() });
    let mut session = idle_session(&rig).await;
    session.prompt("spawn").await.expect("prompt");
    let mut parents = Vec::new();
    while parents.len() < 3 {
        if let SessionEventKind::SubagentsUpdated { changed, .. } = session
            .until(|e| matches!(e, SessionEventKind::SubagentsUpdated { changed, .. } if !changed.is_empty()))
            .await
        {
            parents.extend(changed.into_iter().map(|c| (c.id, c.parent_id)));
        }
    }
    let expected = [("c1", None), ("c2", Some("c1")), ("c3", Some("c2"))]
        .map(|(id, parent)| (id.to_owned(), parent.map(str::to_owned)));
    assert_eq!(parents, expected);
    let deleted = session
        .ask(|reply| SessionCommand::Subagent {
            subagent_id: "c3".to_owned(),
            action: SubagentAction::Delete,
            reply,
        })
        .await;
    assert_eq!(deleted, Ok(()));
    session.until(|e| matches!(e, SessionEventKind::SubagentsUpdated { removed, .. } if removed == &["c3".to_owned()])).await;
    assert_eq!(rig.received("delete_rlm_subagent")[0]["childId"], "c3");
    rig.finish();
}

async fn next(events: &mut tokio::sync::broadcast::Receiver<dirigent_types::AgentEvent>) -> AgentEventKind {
    tokio::time::timeout(crate::support::WAIT, events.recv()).await.expect("agent event").expect("open").kind
}

/// 16. `agent_events` yields the roster snapshot and its updates and `SchedulesChanged`; `agent_request(Roster)`
///     answers the same rows.
#[tokio::test]
async fn daemon_wide_events_and_roster_request() {
    let rig = rig(Scenario::default());
    let mut events = rig.driver.agent_events().expect("Prime has agent events");
    assert!(matches!(next(&mut events).await, AgentEventKind::Status(s) if s.connected));
    assert!(matches!(next(&mut events).await, AgentEventKind::RosterUpdated { resync: true, .. }));
    let session = idle_session(&rig).await;
    session.prompt("hello").await.expect("prompt");
    let key = loop {
        if let AgentEventKind::RosterUpdated { changed, resync: false, .. } = next(&mut events).await
            && let Some(row) = changed.first()
        {
            break row.key.clone();
        }
    };
    let command = ExtensionCommand::Heartbeat(HeartbeatCommand::Set {
        schedule: "every 1h".to_owned(),
        prompt: "ping".to_owned(),
        delivery: ScheduleDelivery::FollowUp,
    });
    session.ask(|reply| SessionCommand::Extension { command, reply }).await.expect("heartbeat");
    while !matches!(next(&mut events).await, AgentEventKind::SchedulesChanged) {}
    let Ok(AgentResponse::Roster(rows)) = rig.driver.agent_request(None, AgentRequest::Roster).await else {
        panic!("roster answer")
    };
    assert_eq!(rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>(), [key]);
    let Ok(AgentResponse::Schedules(jobs)) = rig.driver.agent_request(None, AgentRequest::Schedules).await
    else {
        panic!("schedules answer")
    };
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].delivery, Some(ScheduleDelivery::FollowUp));
    rig.finish();
}

/// 18. `Export(Html)` has the daemon write a private file and answers its bytes; the file is gone afterwards.
#[tokio::test]
async fn export_returns_the_document() {
    let rig = rig(Scenario::default());
    let session = idle_session(&rig).await;
    let bytes = session.ask(|reply| SessionCommand::Export { format: ExportFormat::Html, reply }).await;
    let bytes = bytes.expect("export");
    assert!(String::from_utf8_lossy(&bytes).contains("<html>"));
    let export = &rig.received("export_html")[0];
    let path = std::path::PathBuf::from(export["outputPath"].as_str().expect("outputPath"));
    assert!(!path.exists(), "the temporary export is removed");
    rig.finish();
}
