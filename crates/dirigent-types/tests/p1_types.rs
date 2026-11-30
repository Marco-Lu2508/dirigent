//! Round trips and compatibility of the P1 value types outside the event stream.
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
fn statuses_from_agents_tolerate_new_values() {
    assert_eq!(
        serde_json::from_value::<SubagentStatus>(json!("paused_by_moon")).unwrap(),
        SubagentStatus::Other
    );
    assert_eq!(serde_json::from_value::<CompactionStatus>(json!("queued")).unwrap(), CompactionStatus::Other);
    assert_eq!(serde_json::from_value::<ScheduleStatus>(json!("snoozed")).unwrap(), ScheduleStatus::Other);
    assert_eq!(serde_json::from_value::<GoalStatus>(json!("dreaming")).unwrap(), GoalStatus::Other);
    assert_eq!(serde_json::from_value::<ControlKind>(json!("temperature")).unwrap(), ControlKind::Other);
    assert_eq!(serde_json::from_value::<RosterStatus>(json!("asleep")).unwrap(), RosterStatus::Other);
    let reason: CompactionReason = serde_json::from_value(json!("memory_pressure")).unwrap();
    assert_eq!(reason, CompactionReason::Other("memory_pressure".into()));
    assert_eq!(serde_json::to_value(&reason).unwrap(), json!("memory_pressure"));
    assert_eq!(
        serde_json::from_value::<CompactionReason>(json!("overflow")).unwrap(),
        CompactionReason::Overflow
    );
    assert_eq!(serde_json::to_value(CompactionReason::Manual).unwrap(), json!("manual"));
}

#[test]
fn compaction_and_question_items_round_trip() {
    let compaction = TranscriptItem::Compaction(Compaction {
        reason: Some(CompactionReason::Threshold),
        summary: Some("kept the API".into()),
        tokens_before: Some(90_000),
        ..Compaction::new("c1", CompactionStatus::Completed)
    });
    let json = round_trip(&compaction);
    assert_eq!(json["type"], "compaction");
    assert_eq!(json["status"], "completed");
    let question = TranscriptItem::Question(QuestionRequest {
        id: QuestionId::new("q1"),
        message: "Name?".into(),
        kind: QuestionKind::Text,
        resolution: Some(QuestionResolution::Answered { answers: vec!["Ada".into()] }),
    });
    let json = round_trip(&question);
    assert_eq!(
        json,
        json!({"type": "question", "id": "q1", "message": "Name?", "kind": {"type": "text"}, "resolution": {"outcome": "answered", "answers": ["Ada"]}})
    );
    let user = TranscriptItem::UserMessage {
        id: MessageId::new("u1"),
        text: "see file".into(),
        attachments: vec![AttachmentMeta {
            id: AttachmentId::new("a1"),
            name: "a.png".into(),
            mime: "image/png".into(),
            kind: AttachmentKind::Image,
            size: 3,
        }],
    };
    round_trip(&user);
    let note = TranscriptItem::AgentNote { kind: "goal_context".into(), text: "Goal: ship".into() };
    assert_eq!(
        round_trip(&note),
        json!({"type": "agent_note", "kind": "goal_context", "text": "Goal: ship"})
    );
}

#[test]
fn title_sources_rank_and_user_titles_are_final() {
    use TitleSource::{Agent, Auto, Default, User};
    let all = [Default, Auto, Agent, User];
    let accepted: Vec<(TitleSource, TitleSource)> = all
        .iter()
        .flat_map(|&old| all.iter().map(move |&new| (old, new)))
        .filter(|(old, new)| old.accepts(*new))
        .collect();
    let expected = vec![
        (Default, Default),
        (Default, Auto),
        (Default, Agent),
        (Default, User),
        (Auto, Auto),
        (Auto, Agent),
        (Auto, User),
        (Agent, Agent),
        (Agent, User),
        (User, User),
    ];
    assert_eq!(accepted, expected);
}

#[test]
fn token_usage_moved_but_keeps_its_shape() {
    let mut usage =
        TokenUsage { input_tokens: u64::MAX, output_tokens: 2, cache_read_tokens: 0, cache_write_tokens: 0 };
    assert_eq!(usage.total(), u64::MAX);
    usage.add(&TokenUsage { input_tokens: 5, output_tokens: 3, ..TokenUsage::default() });
    assert_eq!((usage.input_tokens, usage.output_tokens), (u64::MAX, 5));
    let old: TokenUsage = serde_json::from_value(json!({"input_tokens": 1, "output_tokens": 2})).unwrap();
    assert_eq!(old.total(), 3);
}

#[test]
fn settings_default_round_trip_and_refuse_unknown_keys() {
    let settings = Settings::default();
    let json = round_trip(&settings);
    for section in ["general", "conversation", "attachments", "shortcuts", "appearance", "catalog", "sandbox"]
    {
        assert!(json.get(section).is_some(), "missing section {section}: {json}");
    }
    assert_eq!(serde_json::from_value::<Settings>(json!({})).unwrap(), settings);
    assert!(serde_json::from_value::<Settings>(json!({"general": {"no_such_key": 1}})).is_err());
    assert_eq!(settings.catalog.keep_versions, 2);
}

#[test]
fn global_events_have_their_shapes() {
    let project = ProjectInfo {
        id: ProjectId::new("p1"),
        name: "Dirigent".into(),
        path: "/w/dirigent".into(),
        color: None,
        default_agent: None,
        sort_order: 0,
        scripts: vec![ProjectScript {
            id: ScriptId::new("sc1"),
            kind: ScriptKind::Setup,
            name: "deps".into(),
            command: "just setup".into(),
            sort_order: 0,
            last_exit_code: None,
        }],
        created_at_ms: 1,
    };
    let json = round_trip(&GlobalEvent::ProjectUpserted(project));
    assert_eq!(json["type"], "project_upserted");
    let run = ScriptRunEvent::Output { run_id: ScriptRunId::new("r1"), offset: 4, text: "ok\n".into() };
    assert_eq!(round_trip(&GlobalEvent::ScriptRun(run))["data"]["type"], "output");
    assert_eq!(round_trip(&GlobalEvent::SettingsChanged(Box::default()))["type"], "settings_changed");
    assert_eq!(
        round_trip(&GlobalEvent::HistoryChanged { revision: 3 }),
        json!({"type": "history_changed", "data": {"revision": 3}})
    );
    let status = AgentRuntimeStatus {
        connected: true,
        version: Some("1.2.3".into()),
        features: vec![AgentFeature::Roster],
        message: None,
    };
    let agent = GlobalEvent::Agent(AgentEvent {
        agent_id: AgentId::new("prime-agent"),
        kind: AgentEventKind::Status(status),
    });
    assert_eq!(
        round_trip(&agent),
        json!({"type": "agent", "data": {"agent_id": "prime-agent", "kind": {"type": "status", "data": {"connected": true, "version": "1.2.3", "features": ["roster"]}}}})
    );
    assert_eq!(
        round_trip(&GlobalEvent::Catalog(CatalogEvent::Reload)),
        json!({"type": "catalog", "data": {"type": "reload"}})
    );
    let login = CatalogEvent::Login(LoginEvent::Link {
        login_id: "l1".into(),
        url: "https://example.org/device".into(),
    });
    let json = round_trip(&GlobalEvent::Catalog(login));
    assert_eq!(
        json["data"],
        json!({"type": "login", "data": {"type": "link", "login_id": "l1", "url": "https://example.org/device"}})
    );
}

#[test]
fn extension_commands_and_controls_round_trip() {
    let goal = ExtensionCommand::Goal(GoalCommand::Set { objective: "ship".into(), token_budget: None });
    assert_eq!(round_trip(&goal), json!({"type": "goal", "data": {"type": "set", "objective": "ship"}}));
    round_trip(&ExtensionCommand::Autonomy(AutonomyCommand::Off));
    round_trip(&ExtensionCommand::Refine { instructions: Some("shorter".into()) });
    round_trip(&ExtensionResult::Heartbeat(None));
    assert_eq!(round_trip(&ControlValue::Toggle(true)), json!({"toggle": true}));
    assert_eq!(
        round_trip(&SubagentAction::Steer { text: "focus".into() }),
        json!({"type": "steer", "text": "focus"})
    );
    round_trip(&ScheduleDraft {
        id: None,
        name: Some("nightly".into()),
        schedule: "0 3 * * *".into(),
        prompt: "check".into(),
        delivery: Some(ScheduleDelivery::NewSession),
    });
}

#[test]
fn history_types_round_trip() {
    let session = HistorySession {
        key: "claude-code:abc".into(),
        agent_id: AgentId::new("claude-code"),
        native_id: "abc".into(),
        title: Some("Fix tests".into()),
        cwd: Some("/w".into()),
        project: None,
        git_branch: Some("main".into()),
        models: vec!["model-a".into()],
        created_at_ms: 1,
        updated_at_ms: 2,
        message_count: 4,
        usage: TokenUsage { input_tokens: 10, ..TokenUsage::default() },
        parent_key: None,
        dirigent_session: None,
        resumable: true,
    };
    round_trip(&session);
    round_trip(&HistoryFilter::default());
    assert_eq!(serde_json::from_value::<HistoryFilter>(json!({})).unwrap(), HistoryFilter::default());
}

#[test]
fn ids_are_transparent_strings() {
    assert_eq!(serde_json::to_value(QueueItemId::new("q1")).unwrap(), json!("q1"));
    assert_eq!(CompactionId::from("c1").to_string(), "c1");
    assert_eq!(ProjectId::new("p").as_str(), "p");
}
