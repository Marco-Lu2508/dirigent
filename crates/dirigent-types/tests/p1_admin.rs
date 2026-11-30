//! Round trips of the agent-owned admin data (`admin.rs`, `agent_event.rs`, `schedule.rs`) and the remaining
//! history and usage types.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> serde_json::Value {
    let json = serde_json::to_value(value).unwrap();
    let back: T = serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{json}: {e}"));
    assert_eq!(&back, value, "{json}");
    json
}

#[test]
fn admin_types_round_trip() {
    round_trip(&AgentProfile {
        name: "coder".into(),
        is_default: false,
        description: Some("Rust".into()),
        model: None,
    });
    round_trip(&SkillSummary {
        id: "dev/rust".into(),
        name: "Rust".into(),
        category: Some("dev".into()),
        description: None,
        enabled: true,
        locked: false,
    });
    round_trip(&SkillDocument { id: "dev/rust".into(), content: "# Rust".into() });
    let memory = MemorySnapshot {
        entries: vec![MemoryEntry { id: "m1".into(), scope: MemoryScope::User, text: "likes tests".into() }],
        limits: vec![MemoryLimit { scope: MemoryScope::Agent, used_chars: 10, max_chars: 2_200 }],
    };
    round_trip(&memory);
    assert_eq!(serde_json::from_value::<MemoryScope>(json!("team")).unwrap(), MemoryScope::Other);
    let models = ModelCatalog {
        providers: vec![ModelProvider {
            id: "p".into(),
            name: "Provider".into(),
            authenticated: true,
            models: vec![ModelEntry { id: "m".into(), name: "Model".into(), context_window: Some(200_000) }],
        }],
    };
    round_trip(&models);
    let saved = SavedSessionPage {
        sessions: vec![SavedSession {
            path: "/home/u/.agent/sessions/a.jsonl".into(),
            id: "a".into(),
            cwd: "/w".into(),
            name: None,
            modified_at_ms: 1,
            message_count: 3,
            first_message: "hi".into(),
            parent_path: None,
        }],
        next_cursor: Some("c".into()),
    };
    round_trip(&saved);
    round_trip(&FactoryOverview {
        runs: vec![FactoryRun { id: "f1".into(), name: "build".into(), status: "running".into() }],
        spec_count: 2,
    });
}

#[test]
fn roster_and_schedule_types_round_trip() {
    let entry = RosterEntry {
        key: "k1".into(),
        name: "main".into(),
        status: RosterStatus::Running,
        activity: "editing".into(),
        cwd: Some("/w".into()),
        parent_key: None,
        depth: 0,
        model: None,
        last_activity_at_ms: Some(5),
        handle: Some("h1".into()),
        resume_path: None,
        session: Some(SessionId::new("s1")),
    };
    round_trip(&entry);
    let event =
        AgentEventKind::RosterUpdated { changed: vec![entry], removed: vec!["k0".into()], resync: false };
    assert_eq!(round_trip(&event)["type"], "roster_updated");
    assert_eq!(round_trip(&AgentEventKind::SchedulesChanged), json!({"type": "schedules_changed"}));
    let run = ScheduleRun {
        id: "r1".into(),
        job_id: "j1".into(),
        status: ScheduleRunStatus::Succeeded,
        started_at_ms: 1,
        ended_at_ms: Some(2),
        agent_session_id: None,
        error: None,
    };
    round_trip(&run);
    assert_eq!(
        serde_json::from_value::<ScheduleRunStatus>(json!("skipped")).unwrap(),
        ScheduleRunStatus::Other
    );
    for action in [
        ScheduleAction::Pause,
        ScheduleAction::Resume,
        ScheduleAction::RunNow,
        ScheduleAction::Stop,
        ScheduleAction::Delete,
    ] {
        round_trip(&action);
    }
    assert_eq!(serde_json::to_value(ScheduleAction::RunNow).unwrap(), json!("run_now"));
}

#[test]
fn history_hits_and_sources_round_trip() {
    let hit = HistoryHit {
        session: serde_json::from_value(json!({
            "key": "codex:x", "agent_id": "codex", "native_id": "x", "created_at_ms": 1, "updated_at_ms": 2, "message_count": 1
        }))
        .unwrap(),
        item_index: Some(3),
        snippet: Some(HistorySnippet { text: "fix the readme".into(), highlights: vec![[8, 14]] }),
    };
    let json = round_trip(&hit);
    assert_eq!(json["snippet"]["highlights"], json!([[8, 14]]));
    let bare = HistoryHit { snippet: None, item_index: None, ..hit };
    round_trip(&bare);
    let source = HistorySourceStatus {
        agent_id: AgentId::new("codex"),
        roots: vec!["/home/u/.codex/sessions".into()],
        sessions: 4,
        failed: 0,
        watching: true,
        last_scan_ms: Some(9),
    };
    round_trip(&source);
}

#[test]
fn usage_and_goal_types_round_trip() {
    let usage = ContextUsage {
        used: 1,
        size: 2,
        cost: Some(UsageCost { amount_micros: 1_500, currency: "USD".into() }),
        last_turn: None,
    };
    round_trip(&usage);
    let limits = AutonomyLimits {
        max_continuations: Some(3),
        max_turns: None,
        max_tokens: Some(10_000),
        timeout_ms: None,
    };
    round_trip(&AutonomyCommand::On { limits });
    round_trip(&HeartbeatCommand::Set {
        schedule: "every 1h".into(),
        prompt: "status".into(),
        delivery: ScheduleDelivery::FollowUp,
    });
    for status in [
        GoalStatus::Idle,
        GoalStatus::Active,
        GoalStatus::Paused,
        GoalStatus::BudgetLimited,
        GoalStatus::Complete,
        GoalStatus::Error,
    ] {
        round_trip(&status);
    }
}
