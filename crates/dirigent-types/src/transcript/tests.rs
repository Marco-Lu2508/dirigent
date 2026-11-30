use super::*;
use crate::event::SessionEventKind as E;
use crate::ids::{CompactionId, PermissionRequestId, QuestionId, ToolCallId};

fn msg(id: &str) -> MessageId {
    MessageId::new(id)
}

fn user(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::UserMessage { id: msg(id), text: text.into(), attachments: Vec::new() }
}

fn question(id: &str) -> TranscriptItem {
    TranscriptItem::Question(QuestionRequest {
        id: QuestionId::new(id),
        message: "Which file?".into(),
        kind: QuestionKind::Choice {
            options: vec![QuestionOption { id: "a".into(), name: "a.rs".into() }],
            multi: false,
        },
        resolution: None,
    })
}

#[test]
fn chunks_append_to_the_message_with_the_same_id() {
    let mut t = Transcript::new();
    t.apply(&E::AgentMessageChunk { id: msg("m1"), text: "Hel".into() });
    t.apply(&E::AgentMessageChunk { id: msg("m1"), text: "lo".into() });
    t.apply(&E::ThoughtChunk { id: msg("t1"), text: "hmm".into() });
    t.apply(&E::AgentMessageChunk { id: msg("m2"), text: "next".into() });
    assert_eq!(t.items.len(), 3);
    assert_eq!(t.items[0], TranscriptItem::AgentMessage { id: msg("m1"), text: "Hello".into() });
    assert_eq!(t.items[1], TranscriptItem::Thought { id: msg("t1"), text: "hmm".into() });
    assert_eq!(t.items[2], TranscriptItem::AgentMessage { id: msg("m2"), text: "next".into() });
}

#[test]
fn tool_call_updates_merge_and_unknown_updates_create_a_call() {
    let mut t = Transcript::new();
    t.apply(&E::ItemAdded(TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new("c1"),
        title: "Read file".into(),
        kind: ToolKind::Read,
        status: ToolCallStatus::Pending,
        content: vec![],
        locations: vec![],
        raw_input: None,
    })));
    t.apply(&E::ToolCallUpdated(ToolCallUpdate {
        status: Some(ToolCallStatus::Completed),
        content: Some(vec![ToolContent::Text { text: "ok".into() }]),
        ..ToolCallUpdate::new("c1")
    }));
    t.apply(&E::ToolCallUpdated(ToolCallUpdate {
        status: Some(ToolCallStatus::InProgress),
        ..ToolCallUpdate::new("c2")
    }));
    let TranscriptItem::ToolCall(first) = &t.items[0] else { panic!("expected tool call") };
    assert_eq!(first.status, ToolCallStatus::Completed);
    assert_eq!(first.kind, ToolKind::Read);
    assert_eq!(first.content, vec![ToolContent::Text { text: "ok".into() }]);
    let TranscriptItem::ToolCall(second) = &t.items[1] else { panic!("expected tool call") };
    assert_eq!(second.id, ToolCallId::new("c2"));
    assert_eq!(second.status, ToolCallStatus::InProgress);
}

#[test]
fn plan_is_replaced_within_a_turn_and_restarted_after_a_prompt() {
    let entry = |s: &str| PlanEntry {
        content: s.into(),
        priority: PlanEntryPriority::Medium,
        status: PlanEntryStatus::Pending,
    };
    let mut t = Transcript::new();
    t.apply(&E::PlanUpdated { entries: vec![entry("a")] });
    t.apply(&E::PlanUpdated { entries: vec![entry("a"), entry("b")] });
    assert_eq!(t.items.len(), 1);
    t.apply(&E::ItemAdded(user("u2", "again")));
    t.apply(&E::PlanUpdated { entries: vec![entry("c")] });
    assert_eq!(t.items.len(), 3);
    assert_eq!(t.items[2], TranscriptItem::Plan { entries: vec![entry("c")] });
}

#[test]
fn permission_resolution_is_recorded() {
    let mut t = Transcript::new();
    t.apply(&E::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
        id: PermissionRequestId::new("p1"),
        tool_call_id: None,
        title: "Run rm?".into(),
        options: vec![PermissionOption {
            id: "allow".into(),
            name: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        }],
        resolution: None,
    })));
    t.apply(&E::PermissionResolved {
        id: PermissionRequestId::new("p1"),
        resolution: PermissionResolution::Selected { option_id: "allow".into() },
    });
    let TranscriptItem::PermissionRequest(request) = &t.items[0] else { panic!("expected request") };
    assert_eq!(request.resolution, Some(PermissionResolution::Selected { option_id: "allow".into() }));
}

#[test]
fn compaction_with_a_known_id_is_completed_in_place() {
    let mut t = Transcript::new();
    t.apply(&E::ItemAdded(user("u1", "hi")));
    t.apply(&E::ItemAdded(TranscriptItem::Compaction(Compaction::new("c1", CompactionStatus::InProgress))));
    t.apply(&E::AgentMessageChunk { id: msg("m1"), text: "after".into() });
    let done = Compaction {
        summary: Some("summary".into()),
        tokens_before: Some(9_000),
        ..Compaction::new("c1", CompactionStatus::Completed)
    };
    t.apply(&E::ItemAdded(TranscriptItem::Compaction(done.clone())));
    t.apply(&E::ItemAdded(TranscriptItem::Compaction(Compaction::new("c2", CompactionStatus::Failed))));
    assert_eq!(t.items.len(), 4, "{:?}", t.items);
    assert_eq!(t.items[1], TranscriptItem::Compaction(done));
    let TranscriptItem::Compaction(second) = &t.items[3] else { panic!("expected compaction") };
    assert_eq!(second.id, CompactionId::new("c2"));
}

#[test]
fn question_is_resolved_and_a_repeated_question_replaces_it() {
    let mut t = Transcript::new();
    t.apply(&E::ItemAdded(question("q1")));
    t.apply(&E::ItemAdded(question("q1")));
    assert_eq!(t.items.len(), 1);
    let answer = QuestionResolution::Answered { answers: vec!["a".into()] };
    t.apply(&E::QuestionResolved { id: QuestionId::new("q1"), resolution: answer.clone() });
    t.apply(&E::QuestionResolved {
        id: QuestionId::new("unknown"),
        resolution: QuestionResolution::Declined,
    });
    let TranscriptItem::Question(request) = &t.items[0] else { panic!("expected question") };
    assert_eq!(request.resolution, Some(answer));
}

#[test]
fn transcript_replaced_swaps_the_items_and_marks_the_resync() {
    let mut t = Transcript::new();
    t.apply(&E::ItemAdded(user("u1", "old")));
    t.apply(&E::AgentMessageChunk { id: msg("m1"), text: "old reply".into() });
    let snapshot = vec![user("u1", "hi"), TranscriptItem::AgentMessage { id: msg("m9"), text: "re".into() }];
    t.apply(&E::TranscriptReplaced { items: snapshot.clone() });
    assert_eq!(t.items.len(), 3);
    assert_eq!(&t.items[..2], &snapshot[..]);
    assert_eq!(
        t.items[2],
        TranscriptItem::Notice { level: NoticeLevel::Info, text: TRANSCRIPT_RESYNC_NOTICE.to_owned() }
    );
    // Later events apply on top of the snapshot.
    t.apply(&E::AgentMessageChunk { id: msg("m9"), text: "ad".into() });
    assert_eq!(t.items[1], TranscriptItem::AgentMessage { id: msg("m9"), text: "read".into() });
}

#[test]
fn unknown_items_decode_and_change_nothing() {
    let mut t = Transcript::new();
    t.apply(&E::ItemAdded(user("u1", "hi")));
    let before = t.clone();
    t.apply(&E::ItemAdded(TranscriptItem::Unknown));
    assert_eq!(t, before);
    let newer: TranscriptItem = serde_json::from_str(r#"{"type":"hologram","depth":3}"#).unwrap();
    assert_eq!(newer, TranscriptItem::Unknown);
}

#[test]
fn p0_user_message_without_attachments_round_trips_byte_for_byte() {
    let p0 = r#"{"type":"user_message","id":"u1","text":"hi"}"#;
    let item: TranscriptItem = serde_json::from_str(p0).unwrap();
    assert_eq!(item, user("u1", "hi"));
    assert_eq!(serde_json::to_string(&item).unwrap(), p0);
}

#[test]
fn items_round_trip_through_json() {
    let item = TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new("c1"),
        title: "Edit".into(),
        kind: ToolKind::Edit,
        status: ToolCallStatus::Completed,
        content: vec![ToolContent::Diff {
            path: "a.rs".into(),
            old_text: None,
            new_text: "fn a() {}".into(),
        }],
        locations: vec![ToolLocation { path: "a.rs".into(), line: Some(1) }],
        raw_input: Some(serde_json::json!({"path": "a.rs"})),
    });
    let json = serde_json::to_string(&item).unwrap();
    assert!(json.contains("\"type\":\"tool_call\""));
    let back: TranscriptItem = serde_json::from_str(&json).unwrap();
    assert_eq!(back, item);
}
