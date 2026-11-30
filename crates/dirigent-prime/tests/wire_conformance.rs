//! Conformance: every `Command` envelope parses as pa-types v0.10.5's `DaemonCommandWire::Envelope`, and re-serialises
//! to the same JSON (apart from the `rest` catch-all, which is empty for our commands).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

use dirigent_prime::wire::command::{AttachCommand, CreateCommand, PromptCommand};
use dirigent_prime::wire::{Command, envelope};
use pa_types::daemon::DaemonCommandWire;
use serde_json::{Value, json};

/// One representative value per `Command` variant.
fn cases() -> Vec<(&'static str, Command)> {
    vec![
        ("list", Command::List { all: true }),
        ("roster_subscribe", Command::RosterSubscribe),
        ("roster_unsubscribe", Command::RosterUnsubscribe),
        (
            "create",
            Command::Create(CreateCommand {
                config: Some(json!({"cwd": "/work"})),
                name: Some("probe".into()),
                lifecycle: Some("resident".into()),
                ..CreateCommand::default()
            }),
        ),
        (
            "attach",
            Command::Attach(AttachCommand {
                active_session_id: "a1".into(),
                client_id: Some("c1".into()),
                capabilities: Some(vec!["event_sequence".into()]),
                resume_cursor: Some(json!({"generation": "g", "sequence": 3})),
            }),
        ),
        ("detach", Command::Detach { active_session_id: "a1".into() }),
        ("kill", Command::Kill { active_session_id: "a1".into() }),
        (
            "prompt",
            Command::Prompt(PromptCommand {
                active_session_id: "a1".into(),
                message: "hi".into(),
                streaming_behavior: Some("followUp".into()),
            }),
        ),
        ("steer", Command::Steer { active_session_id: "a1".into(), message: "m".into(), require_busy: true }),
        ("abort", Command::Abort { active_session_id: "a1".into() }),
        ("get_state", Command::GetState { active_session_id: "a1".into() }),
        ("get_messages", Command::GetMessages { active_session_id: "a1".into() }),
        ("get_rlm_children", Command::GetRlmChildren { active_session_id: "a1".into() }),
        ("get_context_tree", Command::GetContextTree { active_session_id: "a1".into() }),
        ("get_session_stats", Command::GetSessionStats { active_session_id: "a1".into() }),
        (
            "cancel_rlm_child",
            Command::CancelRlmChild { active_session_id: "a1".into(), child_id: "c".into() },
        ),
        (
            "delete_rlm_subagent",
            Command::DeleteRlmSubagent { active_session_id: "a1".into(), child_id: "c".into() },
        ),
        (
            "set_model",
            Command::SetModel { active_session_id: "a1".into(), provider: "p".into(), model_id: "m".into() },
        ),
        (
            "set_thinking_level",
            Command::SetThinkingLevel { active_session_id: "a1".into(), level: "high".into() },
        ),
        ("get_available_models", Command::GetAvailableModels { active_session_id: "a1".into() }),
        ("get_model_catalog", Command::GetModelCatalog { active_session_id: "a1".into() }),
        (
            "compact",
            Command::Compact { active_session_id: "a1".into(), custom_instructions: Some("focus".into()) },
        ),
        ("abort_compaction", Command::AbortCompaction { active_session_id: "a1".into() }),
        (
            "set_auto_compaction",
            Command::SetAutoCompaction { active_session_id: "a1".into(), enabled: false },
        ),
        (
            "refine",
            Command::Refine {
                active_session_id: "a1".into(),
                instructions: Some("tidy".into()),
                rollback_id: None,
            },
        ),
        ("heartbeat_get", Command::HeartbeatGet { active_session_id: "a1".into() }),
        (
            "heartbeat_set",
            Command::HeartbeatSet {
                active_session_id: "a1".into(),
                schedule: "every 1h".into(),
                prompt: "p".into(),
                delivery_mode: Some("steer".into()),
            },
        ),
        (
            "heartbeat_update",
            Command::HeartbeatUpdate { active_session_id: "a1".into(), action: "pause".into() },
        ),
        ("heartbeats_list", Command::HeartbeatsList),
        (
            "heartbeat_manage",
            Command::HeartbeatManage {
                active_session_id: "a1".into(),
                job_id: "j".into(),
                action: "stop".into(),
            },
        ),
        (
            "export_html",
            Command::ExportHtml { active_session_id: "a1".into(), output_path: Some("/tmp/x.html".into()) },
        ),
        ("export_jsonl", Command::ExportJsonl { active_session_id: "a1".into(), output_path: None }),
        (
            "list_saved_sessions",
            Command::ListSavedSessions {
                cwd: Some("/work".into()),
                session_dir: None,
                limit: Some(20),
                cursor: None,
            },
        ),
        (
            "factory_activity",
            Command::FactoryActivity {
                active_session_id: "a1".into(),
                action: "overview".into(),
                run_id: None,
                spec_id: None,
                timeout_ms: Some(500),
            },
        ),
        ("get_rlm_max_depth_status", Command::GetRlmMaxDepthStatus { active_session_id: "a1".into() }),
    ]
}

/// Removes the `rest` catch-all and explicit `null` members from both sides before comparing. pa-types writes
/// `"scope": null` for `list_saved_sessions` because its `scope` field is a defaulted `Value`; an absent field and
/// `null` are equivalent to the daemon, so Dirigent omits it. Every non-null member is still compared.
fn normalise(v: Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(k, v)| k != "rest" && !v.is_null())
                .map(|(k, v)| (k, normalise(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(normalise).collect()),
        other => other,
    }
}

#[test]
fn every_command_envelope_parses_as_pa_types_v0_10_5_and_round_trips() {
    let all = cases();
    assert_eq!(all.len(), 35, "one case per Command variant (brief: 35 table cases)");
    for (name, command) in all {
        let wire = envelope("req-1", "client-1", &command);
        let parsed: DaemonCommandWire = serde_json::from_value(wire.clone())
            .unwrap_or_else(|e| panic!("{name}: pa-types rejected the envelope: {e}\n{wire}"));
        let DaemonCommandWire::Envelope(env) = &parsed else {
            panic!("{name}: parsed as a bare command, not an envelope");
        };
        assert_eq!(env.id, "req-1", "{name}: id");
        assert_eq!(env.client_id.as_deref(), Some("client-1"), "{name}: clientId");
        let back = serde_json::to_value(&parsed).expect("re-serialise");
        assert_eq!(normalise(back), normalise(wire), "{name}: round trip");
    }
}

#[test]
fn list_envelope_matches_the_protocol_example() {
    // Shape from docs/plans/P1-prime-protocol.md section 2 (verified against the 0.10.5 binary).
    let v = envelope("c_1", "dirigent-prime-test", &Command::List { all: false });
    assert_eq!(v["type"], "command");
    assert_eq!(v["protocol"]["name"], "prime-agent.daemon");
    assert_eq!(v["protocol"]["version"], 7);
    assert_eq!(v["command"]["type"], "list");
}
