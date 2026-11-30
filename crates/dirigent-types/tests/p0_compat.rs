//! P0 data keeps decoding: events, sessions, agents and capabilities written by the P0 build parse with the P1
//! types and serialise back byte for byte (compatibility rules 2 and 3 of `docs/plans/P1-contracts.md`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{
    AgentCapabilities, AgentInfo, SessionEvent, SessionEventKind, SessionInfo, SessionState, Transcript,
    TranscriptItem,
};

/// One event of every P0 kind, as the P0 build stored them (field order of the P0 structs).
const P0_EVENTS: &[&str] = &[
    r#"{"session_id":"s1","kind":{"type":"created","data":{"id":"s1","agent_id":"fake","title":"Fake","cwd":"/w","state":{"state":"starting"},"created_at_ms":1,"updated_at_ms":1}}}"#,
    r#"{"session_id":"s1","kind":{"type":"state_changed","data":{"state":"idle"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"title_changed","data":"Renamed"}}"#,
    r#"{"session_id":"s1","kind":{"type":"item_added","data":{"type":"user_message","id":"u1","text":"hi"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"state_changed","data":{"state":"running"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"agent_message_chunk","data":{"id":"m1","text":"Hel"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"thought_chunk","data":{"id":"t1","text":"hmm"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"item_added","data":{"type":"tool_call","id":"c1","title":"Read","kind":"read","status":"pending","content":[],"locations":[{"path":"a.rs","line":3}],"raw_input":{"path":"a.rs"}}}}"#,
    r#"{"session_id":"s1","kind":{"type":"tool_call_updated","data":{"id":"c1","status":"completed","content":[{"type":"text","text":"ok"},{"type":"diff","path":"a.rs","new_text":"x"},{"type":"terminal","terminal_id":"t"}]}}}"#,
    r#"{"session_id":"s1","kind":{"type":"plan_updated","data":{"entries":[{"content":"a","priority":"high","status":"in_progress"}]}}}"#,
    r#"{"session_id":"s1","kind":{"type":"item_added","data":{"type":"permission_request","id":"p1","tool_call_id":"c1","title":"Run?","options":[{"id":"allow","name":"Allow","kind":"allow_once"}]}}}"#,
    r#"{"session_id":"s1","kind":{"type":"state_changed","data":{"state":"awaiting_permission"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"permission_resolved","data":{"id":"p1","resolution":{"outcome":"selected","option_id":"allow"}}}}"#,
    r#"{"session_id":"s1","kind":{"type":"item_added","data":{"type":"notice","level":"warning","text":"careful"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"turn_ended","data":{"stop_reason":"end_turn"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"turn_ended","data":{"stop_reason":{"other":"weird"}}}}"#,
    r#"{"session_id":"s1","kind":{"type":"state_changed","data":{"state":"failed","reason":"agent exited"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"state_changed","data":{"state":"closed"}}}"#,
    r#"{"session_id":"s1","kind":{"type":"closed"}}"#,
];

#[test]
fn p0_events_round_trip_byte_for_byte() {
    for line in P0_EVENTS {
        let event: SessionEvent = serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}"));
        assert_eq!(serde_json::to_string(&event).unwrap(), *line);
        assert!(event.kind.persists_in_log(), "P0 events stay in the log: {line}");
    }
}

#[test]
fn p0_event_log_builds_the_same_transcript() {
    let mut transcript = Transcript::new();
    for line in P0_EVENTS {
        let event: SessionEvent = serde_json::from_str(line).unwrap();
        transcript.apply(&event.kind);
    }
    let kinds: Vec<&str> = transcript
        .items
        .iter()
        .map(|item| match item {
            TranscriptItem::UserMessage { .. } => "user",
            TranscriptItem::AgentMessage { .. } => "agent",
            TranscriptItem::Thought { .. } => "thought",
            TranscriptItem::ToolCall(_) => "tool",
            TranscriptItem::Plan { .. } => "plan",
            TranscriptItem::PermissionRequest(_) => "permission",
            TranscriptItem::TurnEnded { .. } => "turn_ended",
            TranscriptItem::Notice { .. } => "notice",
            _ => "new",
        })
        .collect();
    assert_eq!(
        kinds,
        ["user", "agent", "thought", "tool", "plan", "permission", "notice", "turn_ended", "turn_ended"]
    );
}

#[test]
fn p0_session_info_decodes_with_empty_p1_fields() {
    let p0 = r#"{"id":"s1","agent_id":"fake","title":"Fake","cwd":"/w","state":{"state":"idle"},"created_at_ms":1,"updated_at_ms":2}"#;
    let info: SessionInfo = serde_json::from_str(p0).unwrap();
    assert_eq!(info.state, SessionState::Idle);
    assert!(info.project_id.is_none() && info.archived_at_ms.is_none() && info.forked_from.is_none());
    assert!(info.activity.is_none() && info.agent_session_id.is_none() && info.profile.is_none());
    assert_eq!(serde_json::to_string(&info).unwrap(), p0);
}

#[test]
fn p0_capabilities_give_every_new_flag_false() {
    let p0 = r#"{"load_session":true,"image_prompts":true,"embedded_context":false,"cancel":true,"set_model":false,"steer":false}"#;
    let capabilities: AgentCapabilities = serde_json::from_str(p0).unwrap();
    let expected = AgentCapabilities {
        load_session: true,
        image_prompts: true,
        cancel: true,
        ..AgentCapabilities::default()
    };
    assert_eq!(capabilities, expected);
    let empty: AgentCapabilities = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, AgentCapabilities::default());
}

#[test]
fn p0_agent_info_round_trips() {
    let p0 = r#"{"id":"fake","name":"Fake agent","protocol":"acp","available":true}"#;
    let info: AgentInfo = serde_json::from_str(p0).unwrap();
    assert!(info.runtime.is_none() && info.description.is_none());
    assert_eq!(serde_json::to_string(&info).unwrap(), p0);
}

#[test]
fn unit_session_events_carry_no_data() {
    for (kind, json) in [
        (SessionEventKind::Closed, r#"{"type":"closed"}"#),
        (SessionEventKind::Deleted, r#"{"type":"deleted"}"#),
    ] {
        assert_eq!(serde_json::to_string(&kind).unwrap(), json);
        assert_eq!(serde_json::from_str::<SessionEventKind>(json).unwrap(), kind);
    }
}
