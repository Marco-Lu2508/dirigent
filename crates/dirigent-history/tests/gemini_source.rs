//! Acceptance tests for the Gemini CLI source (docs/plans/P1-history-parsers.md, H3) against the synthetic fixtures
//! in `tests/fixtures/gemini-cli/.gemini`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::gemini::{AGENT_ID, GeminiCliSource};
use dirigent_history::{HistorySource, ScanEntry, SessionKey, SourceLocation};
use dirigent_types::{MessageId, ToolCallId, ToolCallStatus, ToolKind, TranscriptItem};

const MAIN_JSON: &str = "session-2026-03-01T10-00-0b9a1c2e-0000-4a5b-8c9d-0000000000a1";
const REWIND_JSONL: &str = "session-2026-03-02T09-00-0b9a1c2e-0000-4a5b-8c9d-0000000000a2";
const OTHER_JSON: &str = "session-2026-03-03T08-00-0b9a1c2e-0000-4a5b-8c9d-0000000000a3";
const SUBAGENT: &str = "0b9a1c2e-0000-4a5b-8c9d-0000000000b1";
const PARENT: &str = "0b9a1c2e-0000-4a5b-8c9d-0000000000a1";

fn fixture_base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gemini-cli/.gemini")
}

fn source() -> GeminiCliSource {
    GeminiCliSource::with_base_dir(fixture_base())
}

fn chat_path(file: &str) -> PathBuf {
    let base = fixture_base();
    let direct = base.join("tmp/demo-proj/chats").join(format!("{file}.json"));
    if direct.exists() {
        return direct;
    }
    let jsonl = base.join("tmp/demo-proj/chats").join(format!("{file}.jsonl"));
    if jsonl.exists() {
        return jsonl;
    }
    base.join("tmp/other-proj/chats").join(format!("{file}.json"))
}

fn entry_at(path: &Path) -> ScanEntry {
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

#[test]
fn gemini_c1_scan_lists_chat_files_only() {
    let entries = source().scan().unwrap();
    let names: Vec<String> = entries
        .iter()
        .map(|entry| entry.location.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries.len(), 4, "{names:?}");
    assert!(names.iter().any(|name| name.contains(SUBAGENT)), "{names:?}");
    assert!(!names.iter().any(|name| name == ".project_root" || name == "projects.json"), "{names:?}");
    for entry in &entries {
        assert_eq!(entry.stamp.len, std::fs::metadata(&entry.location.path).unwrap().len());
    }
}

#[test]
fn gemini_c1_missing_store_is_empty() {
    let missing = GeminiCliSource::with_base_dir("/nonexistent/gemini-home/.gemini");
    let found = missing.scan().unwrap();
    assert_eq!(found.len(), 0, "{found:?}");
}

#[test]
fn gemini_c2_summary_of_the_main_json_session() {
    let entry = entry_at(&chat_path(MAIN_JSON));
    let meta = source().read_meta(&entry).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, PARENT));
    assert_eq!(meta.title.as_deref(), Some("Read the README and summarise it."));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"), "from .project_root");
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, ["gemini-2.5-pro"]);
    assert_eq!(meta.created_at_ms, support::ms("2026-03-01T10:00:00Z"));
    assert_eq!(meta.updated_at_ms, support::ms("2026-03-01T10:00:20Z"));
    assert_eq!(meta.message_count, 4);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.stamp, entry.stamp);
}

#[test]
fn gemini_c3_transcript_of_the_main_json_session() {
    let loaded = source().load(&entry_at(&chat_path(MAIN_JSON)).location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let readme = "/home/dev/demo/README.md";
    let main_rs = "/home/dev/demo/src/main.rs";
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("m-1"),
            text: "Read the README and summarise it.".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought {
            id: MessageId::new("m-2#thought"),
            text: "Plan: Read the file first.".into(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("m-2#text"),
            text: "The README describes a small demo.".into(),
        },
        TranscriptItem::ToolCall(dirigent_types::ToolCall {
            id: ToolCallId::new("read_file-1"),
            title: format!("ReadFile {readme}"),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![dirigent_types::ToolContent::Text { text: "# Demo".into() }],
            locations: vec![dirigent_types::ToolLocation { path: readme.into(), line: None }],
            raw_input: Some(serde_json::json!({ "file_path": readme })),
        }),
        TranscriptItem::UserMessage {
            id: MessageId::new("m-3"),
            text: "Now fix the typo in main.rs".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("m-4#text"),
            text: "I could not apply the fix.".into(),
        },
        TranscriptItem::ToolCall(dirigent_types::ToolCall {
            id: ToolCallId::new("replace-1"),
            title: format!("Edit {main_rs}"),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Failed,
            content: vec![dirigent_types::ToolContent::Text { text: "could not match old_string".into() }],
            locations: vec![dirigent_types::ToolLocation { path: main_rs.into(), line: None }],
            raw_input: Some(serde_json::json!({
                "file_path": main_rs, "old_string": "pritnln!", "new_string": "println!"
            })),
        }),
    ];
    assert_eq!(loaded.transcript.items, expected);
}

#[test]
fn gemini_c4_jsonl_replay_skips_bad_lines_and_applies_set() {
    let loaded = source().load(&entry_at(&chat_path(REWIND_JSONL)).location).unwrap();
    assert_eq!(loaded.skipped_lines, 1, "one line that is not JSON");
    // The $set record replaces the whole message list; the rewind and the earlier messages are gone.
    let expected = vec![TranscriptItem::UserMessage {
        id: MessageId::new("j-4"),
        text: "Prompt after the list was replaced".into(),
        attachments: Vec::new(),
    }];
    assert_eq!(loaded.transcript.items, expected);
    assert_eq!(loaded.meta.title.as_deref(), Some("Summary of the replaced list"), "$set.summary wins");
    assert_eq!(loaded.meta.message_count, 1);
    assert_eq!(loaded.meta.cwd.as_deref(), Some("/home/dev/demo"));
}

#[test]
fn gemini_c7_read_meta_and_load_agree() {
    for file in [MAIN_JSON, REWIND_JSONL, OTHER_JSON] {
        let entry = entry_at(&chat_path(file));
        let meta = source().read_meta(&entry).unwrap().unwrap();
        assert_eq!(source().load(&entry.location).unwrap().meta, meta, "{file}");
    }
}

#[test]
fn gemini_c6_base_directory_follows_gemini_cli_home() {
    let env = dirigent_history::SourceEnv::new(Some(PathBuf::from("/home/u")));
    assert_eq!(GeminiCliSource::new(&env).base_dir(), Some(Path::new("/home/u/.gemini")));
    let env = env.with_var("GEMINI_CLI_HOME", "/g");
    assert_eq!(GeminiCliSource::new(&env).base_dir(), Some(Path::new("/g/.gemini")));
    let env = env.with_var("GEMINI_CLI_HOME", "");
    assert_eq!(GeminiCliSource::new(&env).base_dir(), Some(Path::new("/home/u/.gemini")));
}

#[test]
fn gemini_c8_builtin_registry_finds_fixtures_through_the_variable() {
    let home = fixture_base().parent().unwrap().to_path_buf();
    let env = dirigent_history::SourceEnv::new(Some(PathBuf::from("/nonexistent-home")))
        .with_var("GEMINI_CLI_HOME", home);
    let registry = dirigent_history::SourceRegistry::with_builtin_sources(&env);
    let source = registry.get(&dirigent_types::AgentId::new(AGENT_ID)).unwrap();
    assert_eq!(source.scan().unwrap().len(), 4);
}

#[test]
fn gemini_9_rewind_drops_the_target_and_everything_after() {
    let dir = tempfile::tempdir().unwrap();
    let chats = dir.path().join("tmp/p/chats");
    std::fs::create_dir_all(&chats).unwrap();
    let file = chats.join("session-rewind.jsonl");
    let lines = [
        r#"{"sessionId":"0b9a1c2e-0000-4a5b-8c9d-0000000000c1","projectHash":"h"}"#,
        r#"{"id":"r-1","type":"user","content":"kept"}"#,
        r#"{"id":"r-2","type":"user","content":"dropped one"}"#,
        r#"{"id":"r-3","type":"user","content":"dropped two"}"#,
        r#"{"$rewindTo":"r-2"}"#,
    ];
    std::fs::write(&file, lines.join("\n")).unwrap();
    let source = GeminiCliSource::with_base_dir(dir.path());
    let loaded = source.load(&SourceLocation::file(&file)).unwrap();
    let expected = vec![TranscriptItem::UserMessage {
        id: MessageId::new("r-1"),
        text: "kept".into(),
        attachments: Vec::new(),
    }];
    assert_eq!(loaded.transcript.items, expected);
}

#[test]
fn gemini_11_subagent_has_its_parent() {
    let path = fixture_base().join("tmp/demo-proj/chats").join(PARENT).join(format!("{SUBAGENT}.jsonl"));
    let meta = source().read_meta(&entry_at(&path)).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, SUBAGENT));
    assert_eq!(meta.parent, Some(SessionKey::new(AGENT_ID, PARENT)));
}

#[test]
fn gemini_12_cwd_from_projects_json_when_no_project_root() {
    let meta = source().read_meta(&entry_at(&chat_path(OTHER_JSON))).unwrap().unwrap();
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/other"));
    assert_eq!(meta.title.as_deref(), Some("Hello from another project"));
    assert_eq!(meta.models, ["gemini-2.5-flash"]);
}

#[test]
fn gemini_c5_every_byte_prefix_loads_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join(".gemini");
    for file in [MAIN_JSON, REWIND_JSONL, OTHER_JSON] {
        let original = std::fs::read(chat_path(file)).unwrap();
        let relative = chat_path(file).strip_prefix(fixture_base()).unwrap().to_path_buf();
        let target = base.join(relative);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        for end in 0..=original.len() {
            std::fs::write(&target, &original[..end]).unwrap();
            let source = GeminiCliSource::with_base_dir(&base);
            let location = SourceLocation::file(&target);
            let _ = source.load(&location);
            let _ = source.read_meta(&ScanEntry {
                location,
                stamp: dirigent_history::SourceStamp { len: 0, modified_ms: 0 },
            });
        }
    }
}
