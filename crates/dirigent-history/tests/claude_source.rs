//! Acceptance tests for the Claude Code reference source (docs/plans/P1-history-tasks.md, task H0) against the
//! synthetic fixtures in `tests/fixtures/claude/projects`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::PathBuf;

use dirigent_history::sources::claude::{AGENT_ID, ClaudeCodeSource};
use dirigent_history::{HistoryError, HistorySource, SessionKey, SourceEnv, SourceLocation, TokenUsage};
use dirigent_types::{
    MessageId, PlanEntry, PlanEntryPriority, PlanEntryStatus, StopReason, ToolCall, ToolCallId,
    ToolCallStatus, ToolContent, ToolKind, ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::{BASIC, EDGE, EMPTY, MINIMAL, claude_fixtures, ms, session_file};

fn source() -> ClaudeCodeSource {
    ClaudeCodeSource::with_projects_dir(claude_fixtures())
}

fn entry(id: &str) -> dirigent_history::ScanEntry {
    let path = session_file(&claude_fixtures(), id);
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

#[test]
fn h0_1_scan_lists_session_files_only() {
    let projects = claude_fixtures();
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    let expected: Vec<PathBuf> =
        [BASIC, EDGE, EMPTY, MINIMAL].iter().map(|id| session_file(&projects, id)).collect();
    assert_eq!(found, expected, "sub-agent transcripts and other files are not sessions");
    for entry in &entries {
        assert_eq!(entry.stamp.len, std::fs::metadata(&entry.location.path).unwrap().len());
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn h0_2_summary_of_a_basic_session() {
    let meta = source().read_meta(&entry(BASIC)).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, BASIC));
    assert_eq!(
        meta.title.as_deref(),
        Some("Demo README and typo"),
        "the user's /rename wins, archive marker removed"
    );
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    assert_eq!(meta.models, ["claude-sonnet-4-6", "claude-opus-4-1"]);
    assert_eq!(meta.model(), Some("claude-opus-4-1"));
    assert_eq!(meta.created_at_ms, ms("2026-03-01T10:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-03-01T10:01:04Z"));
    assert_eq!(meta.message_count, 4);
    // msg_01 is written as three lines; only its largest usage payload counts.
    let usage = TokenUsage {
        input_tokens: 1033,
        output_tokens: 117,
        cache_read_tokens: 2100,
        cache_write_tokens: 300,
    };
    assert_eq!(meta.usage, usage);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.stamp, entry(BASIC).stamp);
}

#[test]
fn h0_3_transcript_of_a_basic_session() {
    let loaded = source().load(&entry(BASIC).location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let readme = "/home/dev/demo/README.md";
    let main_rs = "/home/dev/demo/src/main.rs";
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("u-1"),
            text: "Please read the README and summarise it.".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought {
            id: MessageId::new("msg_01#1"),
            text: "The user wants a summary. Read the file first.".into(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("toolu_01"),
            title: format!("Read {readme}"),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "# Demo\nA tiny demo project.".into() }],
            locations: vec![ToolLocation { path: readme.into(), line: None }],
            raw_input: Some(json!({ "file_path": readme })),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("msg_02#2"),
            text: "The README describes a tiny demo project.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
        TranscriptItem::UserMessage {
            id: MessageId::new("u-3"),
            text: format!("Now fix the typo in [main.rs](file://{main_rs})"),
            attachments: Vec::new(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("toolu_02"),
            title: format!("Edit {main_rs}"),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Diff {
                path: main_rs.into(),
                old_text: Some("pritnln!".into()),
                new_text: "println!".into(),
            }],
            locations: vec![ToolLocation { path: main_rs.into(), line: None }],
            raw_input: Some(
                json!({ "file_path": main_rs, "old_string": "pritnln!", "new_string": "println!" }),
            ),
        }),
        TranscriptItem::AgentMessage { id: MessageId::new("msg_04#3"), text: "Fixed.".into() },
    ];
    assert_eq!(loaded.transcript.items, expected);
    assert_eq!(loaded.meta, source().read_meta(&entry(BASIC)).unwrap().unwrap(), "both passes agree");
}

#[test]
fn h0_4_transcript_of_the_edge_cases() {
    let loaded = source().load(&entry(EDGE).location).unwrap();
    assert_eq!(loaded.skipped_lines, 2, "one invalid line and the truncated last line");
    let plan = |content: &str, status| PlanEntry {
        content: content.into(),
        priority: PlanEntryPriority::Medium,
        status,
    };
    let user = |id: &str, text: &str| TranscriptItem::UserMessage {
        id: MessageId::new(id),
        text: text.into(),
        attachments: Vec::new(),
    };
    let expected = vec![
        user("e-2", "/init quickly"),
        user("e-3", "What does this repo do?"),
        TranscriptItem::Plan {
            entries: vec![
                plan("Inspect files", PlanEntryStatus::InProgress),
                plan("Write summary", PlanEntryStatus::Pending),
            ],
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("toolu_11"),
            title: "Build the project".into(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Failed,
            content: vec![ToolContent::Text { text: "error: could not compile".into() }],
            locations: vec![],
            raw_input: Some(json!({ "command": "cargo build", "description": "Build the project" })),
        }),
        TranscriptItem::TurnEnded { stop_reason: StopReason::Cancelled },
        TranscriptItem::Notice {
            level: dirigent_types::NoticeLevel::Error,
            text: "API Error: 529 overloaded".into(),
        },
        TranscriptItem::Notice {
            level: dirigent_types::NoticeLevel::Info,
            text: "Context compacted (auto)".into(),
        },
        user("e-12", "Also check the tests"),
        TranscriptItem::AgentMessage { id: MessageId::new("msg_12#1"), text: "Tests pass.".into() },
        TranscriptItem::TurnEnded { stop_reason: StopReason::MaxTokens },
        user("e-16", "[image]\n\nWhat is in this screenshot?"),
    ];
    assert_eq!(loaded.transcript.items, expected);
    let meta = loaded.meta;
    assert_eq!(meta.title.as_deref(), Some("/init quickly"), "no title record: the first prompt");
    assert_eq!(meta.message_count, 5);
    assert_eq!(meta.git_branch.as_deref(), Some("feature/x"));
    assert_eq!(meta.models, ["claude-sonnet-4-6"], "the <synthetic> placeholder is not a model");
    assert_eq!(meta.created_at_ms, ms("2026-03-02T09:00:01Z"), "isMeta records do not count");
    assert_eq!(meta.updated_at_ms, ms("2026-03-02T09:00:14Z"));
}

#[test]
fn h0_5_fallbacks_without_cwd_or_timestamps() {
    let item = entry(MINIMAL);
    let meta = source().read_meta(&item).unwrap().unwrap();
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/other/proj"), "decoded from the project directory name");
    assert_eq!(meta.updated_at_ms, item.stamp.modified_ms);
    assert_eq!(meta.created_at_ms, meta.updated_at_ms);
    assert_eq!(meta.title.as_deref(), Some("hello"));
    assert!(meta.models.is_empty(), "{:?}", meta.models);
    assert_eq!(meta.message_count, 2);
}

#[test]
fn h0_6_a_file_without_conversation_is_empty_not_an_error() {
    let item = entry(EMPTY);
    assert_eq!(source().read_meta(&item).unwrap(), None);
    let items = source().load(&item.location).unwrap().transcript.items;
    assert!(items.is_empty(), "{items:?}");
}

#[test]
fn h0_7_paths_outside_the_store_are_not_found() {
    let outside = SourceLocation::file("/etc/passwd");
    assert!(matches!(source().load(&outside), Err(HistoryError::NotFound(_))));
    let sub_agent = claude_fixtures().join("-home-dev-demo").join(BASIC).join("subagents/agent-a1b2c3.jsonl");
    assert!(matches!(source().load(&SourceLocation::file(sub_agent)), Err(HistoryError::NotFound(_))));
}

#[test]
fn h0_8_directories_follow_claude_config_dir() {
    let env = SourceEnv::new(Some(PathBuf::from("/home/u")));
    assert_eq!(
        ClaudeCodeSource::new(&env).projects_dir(),
        Some(PathBuf::from("/home/u/.claude/projects").as_path())
    );
    let env = env.with_var("CLAUDE_CONFIG_DIR", "/cfg");
    assert_eq!(ClaudeCodeSource::new(&env).watch_roots(), vec![PathBuf::from("/cfg/projects")]);
    let nowhere = ClaudeCodeSource::new(&SourceEnv::new(None));
    let (found, roots) = (nowhere.scan().unwrap(), nowhere.watch_roots());
    assert!(found.is_empty(), "{found:?}");
    assert!(roots.is_empty(), "{roots:?}");
}
