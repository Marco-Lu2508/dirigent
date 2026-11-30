//! P1 session events: golden JSON for every new variant, the log rule, and the `SessionDetail` reducer
//! (`docs/plans/P1-contracts.md` section 4).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::*;
use serde_json::json;

fn sub(id: &str, status: SubagentStatus) -> SubagentInfo {
    serde_json::from_value(json!({"id": id, "name": id, "status": status})).unwrap()
}

fn job(id: &str) -> ScheduledJob {
    serde_json::from_value(json!({"id": id, "schedule": "every 30m", "prompt": "check", "status": "active"}))
        .unwrap()
}

fn controls() -> SessionControls {
    SessionControls {
        options: vec![ControlOption {
            id: "model".into(),
            name: "Model".into(),
            description: None,
            kind: ControlKind::Model,
            source: ControlSource::ConfigOption,
            value: ControlValue::Select("m1".into()),
            choices: vec![ControlChoice {
                value: "m1".into(),
                name: "M1".into(),
                description: None,
                group: None,
            }],
        }],
    }
}

/// Every P1 variant with its exact JSON.
fn golden() -> Vec<(SessionEventKind, serde_json::Value)> {
    let usage = ContextUsage {
        used: 10,
        size: 100,
        cost: None,
        last_turn: Some(TokenUsage { input_tokens: 3, ..TokenUsage::default() }),
    };
    vec![
        (
            SessionEventKind::QuestionResolved {
                id: QuestionId::new("q1"),
                resolution: QuestionResolution::Declined,
            },
            json!({"type": "question_resolved", "data": {"id": "q1", "resolution": {"outcome": "declined"}}}),
        ),
        (
            SessionEventKind::TranscriptReplaced {
                items: vec![TranscriptItem::Notice { level: NoticeLevel::Info, text: "x".into() }],
            },
            json!({"type": "transcript_replaced", "data": {"items": [{"type": "notice", "level": "info", "text": "x"}]}}),
        ),
        (
            SessionEventKind::AgentBound(AgentBinding {
                handle: Some("h".into()),
                ..AgentBinding::new("a1")
            }),
            json!({"type": "agent_bound", "data": {"agent_session_id": "a1", "handle": "h"}}),
        ),
        (
            SessionEventKind::CommandsChanged(vec![AgentCommandInfo {
                name: "compact".into(),
                description: "Compact".into(),
                input_hint: None,
            }]),
            json!({"type": "commands_changed", "data": [{"name": "compact", "description": "Compact"}]}),
        ),
        (
            SessionEventKind::UsageUpdated(usage),
            json!({"type": "usage_updated", "data": {"used": 10, "size": 100, "last_turn": {"input_tokens": 3, "output_tokens": 0, "cache_read_tokens": 0, "cache_write_tokens": 0}}}),
        ),
        (
            SessionEventKind::ControlsChanged(controls()),
            json!({"type": "controls_changed", "data": {"options": [{"id": "model", "name": "Model", "kind": "model", "source": "config_option", "value": {"select": "m1"}, "choices": [{"value": "m1", "name": "M1"}]}]}}),
        ),
        (
            SessionEventKind::QueueChanged(QueueState { items: vec![], paused: true }),
            json!({"type": "queue_changed", "data": {"items": [], "paused": true}}),
        ),
        (
            SessionEventKind::ArchivedChanged { archived_at_ms: Some(5) },
            json!({"type": "archived_changed", "data": {"archived_at_ms": 5}}),
        ),
        (
            SessionEventKind::ActivityChanged(ActivityMark {
                at_ms: 7,
                outcome: ActivityOutcome::Failed,
                unhandled: true,
            }),
            json!({"type": "activity_changed", "data": {"at_ms": 7, "outcome": "failed", "unhandled": true}}),
        ),
        (SessionEventKind::Deleted, json!({"type": "deleted"})),
        (
            SessionEventKind::SubagentsUpdated {
                changed: vec![sub("a", SubagentStatus::Running)],
                removed: vec!["b".into()],
                resync: false,
            },
            json!({"type": "subagents_updated", "data": {"changed": [{"id": "a", "name": "a", "status": "running"}], "removed": ["b"]}}),
        ),
        (SessionEventKind::GoalUpdated(None), json!({"type": "goal_updated", "data": null})),
        (
            SessionEventKind::RefinementUpdated(RefinementInfo {
                status: RefinementStatus::Running,
                summary: None,
                applied_edits: vec![],
                error: None,
            }),
            json!({"type": "refinement_updated", "data": {"status": "running"}}),
        ),
        (
            SessionEventKind::HeartbeatUpdated(Some(job("j1"))),
            json!({"type": "heartbeat_updated", "data": {"id": "j1", "schedule": "every 30m", "prompt": "check", "status": "active", "run_count": 0}}),
        ),
    ]
}

#[test]
fn every_new_event_matches_its_golden_json() {
    for (kind, expected) in golden() {
        assert_eq!(serde_json::to_value(&kind).unwrap(), expected, "{kind:?}");
        assert_eq!(serde_json::from_value::<SessionEventKind>(expected).unwrap(), kind);
    }
    let capabilities = SessionEventKind::CapabilitiesChanged(AgentCapabilities {
        steer: true,
        ..AgentCapabilities::default()
    });
    let json = serde_json::to_value(&capabilities).unwrap();
    assert_eq!(json["type"], "capabilities_changed");
    assert_eq!(json["data"]["steer"], true);
    assert_eq!(serde_json::from_value::<SessionEventKind>(json).unwrap(), capabilities);
    let autonomy =
        SessionEventKind::AutonomyUpdated(AutonomyInfo { enabled: true, ..AutonomyInfo::default() });
    assert_eq!(
        serde_json::from_str::<SessionEventKind>(&serde_json::to_string(&autonomy).unwrap()).unwrap(),
        autonomy
    );
}

#[test]
fn only_transcript_events_go_to_the_log() {
    for (kind, _) in golden() {
        let expected = matches!(
            kind,
            SessionEventKind::QuestionResolved { .. } | SessionEventKind::TranscriptReplaced { .. }
        );
        assert_eq!(kind.persists_in_log(), expected, "{kind:?}");
    }
}

#[test]
fn metadata_events_leave_the_transcript_alone() {
    let mut transcript = Transcript::new();
    transcript.apply(&SessionEventKind::ItemAdded(TranscriptItem::Notice {
        level: NoticeLevel::Info,
        text: "a".into(),
    }));
    let before = transcript.clone();
    for (kind, _) in golden() {
        if !kind.persists_in_log() {
            transcript.apply(&kind);
        }
    }
    assert_eq!(transcript, before);
}

#[test]
fn detail_folds_metadata() {
    let mut detail = SessionDetail::default();
    for (kind, _) in golden() {
        detail.apply(&kind);
    }
    assert_eq!(detail.commands.len(), 1);
    assert_eq!(detail.usage.as_ref().map(|usage| usage.used), Some(10));
    assert_eq!(detail.controls, Some(controls()));
    assert!(detail.queue.paused);
    assert_eq!(detail.goal, None);
    assert_eq!(detail.heartbeat, Some(job("j1")));
    assert_eq!(detail.refinement.as_ref().map(|info| info.status), Some(RefinementStatus::Running));
    assert_eq!(detail.subagents, vec![sub("a", SubagentStatus::Running)]);

    let goal = GoalInfo {
        id: None,
        objective: "ship".into(),
        status: GoalStatus::Active,
        token_budget: Some(100),
        tokens_used: 0,
        time_used_seconds: 0,
        continuations_used: 0,
        last_reason: None,
        last_error: None,
    };
    detail.apply(&SessionEventKind::GoalUpdated(Some(goal.clone())));
    assert_eq!(detail.goal, Some(goal));
    detail.apply(&SessionEventKind::GoalUpdated(None));
    assert_eq!(detail.goal, None);
    detail.apply(&SessionEventKind::AutonomyUpdated(AutonomyInfo {
        enabled: true,
        turns_used: 2,
        ..AutonomyInfo::default()
    }));
    assert_eq!(detail.autonomy.as_ref().map(|info| info.turns_used), Some(2));
    detail.apply(&SessionEventKind::HeartbeatUpdated(None));
    assert_eq!(detail.heartbeat, None);
    detail.apply(&SessionEventKind::CapabilitiesChanged(AgentCapabilities {
        compact: true,
        ..AgentCapabilities::default()
    }));
    assert!(detail.capabilities.compact);
    // Transcript events change nothing.
    let before = detail.clone();
    detail.apply(&SessionEventKind::AgentMessageChunk { id: MessageId::new("m"), text: "x".into() });
    assert_eq!(detail, before);
}

#[test]
fn subagents_upsert_remove_and_resync() {
    let mut detail = SessionDetail::default();
    let update =
        |changed: Vec<SubagentInfo>, removed: Vec<&str>, resync: bool| SessionEventKind::SubagentsUpdated {
            changed,
            removed: removed.into_iter().map(String::from).collect(),
            resync,
        };
    detail.apply(&update(
        vec![sub("a", SubagentStatus::Running), sub("b", SubagentStatus::Running)],
        vec![],
        false,
    ));
    detail.apply(&update(vec![sub("a", SubagentStatus::Done)], vec!["b"], false));
    assert_eq!(detail.subagents, vec![sub("a", SubagentStatus::Done)]);
    detail.apply(&update(vec![sub("c", SubagentStatus::Running)], vec![], true));
    assert_eq!(detail.subagents, vec![sub("c", SubagentStatus::Running)]);
}

#[test]
fn subagent_cap_drops_the_oldest_finished_never_a_running_one() {
    let mut detail = SessionDetail::default();
    let mut first = vec![sub("running-0", SubagentStatus::Running), sub("done-1", SubagentStatus::Done)];
    first.extend((2..SUBAGENT_LIMIT).map(|i| sub(&format!("r{i}"), SubagentStatus::Running)));
    detail.apply(&SessionEventKind::SubagentsUpdated { changed: first, removed: vec![], resync: false });
    assert_eq!(detail.subagents.len(), SUBAGENT_LIMIT);
    let extra = vec![sub("new", SubagentStatus::Running)];
    detail.apply(&SessionEventKind::SubagentsUpdated { changed: extra, removed: vec![], resync: false });
    assert_eq!(detail.subagents.len(), SUBAGENT_LIMIT);
    assert_eq!(detail.subagents[0].id, "running-0", "running entries stay");
    assert!(detail.subagents.iter().all(|info| info.id != "done-1"), "the finished entry went");
    // Only running entries left: the list may exceed the cap rather than drop one.
    let more = vec![sub("newer", SubagentStatus::Running)];
    detail.apply(&SessionEventKind::SubagentsUpdated { changed: more, removed: vec![], resync: false });
    assert_eq!(detail.subagents.len(), SUBAGENT_LIMIT + 1);
}

#[test]
fn awaiting_input_is_busy() {
    assert!(SessionState::AwaitingInput.is_busy());
    let json = serde_json::to_value(SessionState::AwaitingInput).unwrap();
    assert_eq!(json, json!({"state": "awaiting_input"}));
}
