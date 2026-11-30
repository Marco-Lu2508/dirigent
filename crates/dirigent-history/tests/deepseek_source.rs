//! Acceptance tests for the `DeepSeek` source (docs/plans/P1-history-parsers.md, task H14) against the synthetic
//! fixtures in `tests/fixtures/deepseek/sessions`, plus tests that write compressed logs at test time.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::deepseek::{AGENT_ID, DeepSeekSource};
use dirigent_history::{
    HistoryError, HistorySource, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::ms;

const MAIN: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
const EDGE: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
const EMPTY: &str = "0b9a1c2e-7777-4a5b-8c9d-000000000007";

/// The fixture sessions root (a directory of per-cwd folders, never the real home directory).
fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/deepseek/sessions")
}

fn source() -> DeepSeekSource {
    DeepSeekSource::with_sessions_root(fixtures_root())
}

/// Epoch milliseconds of the fixture clock: second `sec` after 2026-11-02T10:00:00Z.
fn t(sec: i64) -> i64 {
    ms("2026-11-02T10:00:00Z") + sec * 1000
}

/// The live log of a fixture session, as the scan lists it.
fn entry(dir: &str, session: &str, file: &str) -> dirigent_history::ScanEntry {
    let path = fixtures_root().join(dir).join(session).join(file);
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

fn main_entry() -> dirigent_history::ScanEntry {
    entry("-home-dev-demo", MAIN, "session.v2.jsonl")
}

// H14 C1: the scan lists the live log of each session and nothing else.

#[test]
fn h14_c1_scan_lists_live_logs_only() {
    let found: Vec<PathBuf> = source().scan().unwrap().into_iter().map(|e| e.location.path).collect();
    let expected: Vec<PathBuf> = [
        ("-home-dev-demo", MAIN, "session.v2.jsonl"),
        ("-home-dev-edge", EDGE, "session.jsonl"),
        ("-home-dev-empty", EMPTY, "session.jsonl"),
    ]
    .iter()
    .map(|(dir, session, file)| fixtures_root().join(dir).join(session).join(file))
    .collect();
    assert_eq!(found, expected, "the older generation v1 is not a session");
    for entry in source().scan().unwrap() {
        let len = std::fs::metadata(&entry.location.path).unwrap().len();
        assert_eq!(entry.stamp.len, len);
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn h14_c1_missing_store_is_empty() {
    let missing = DeepSeekSource::with_sessions_root("/definitely/not/here/sessions");
    let found = missing.scan().unwrap();
    assert_eq!(found.len(), 0, "{found:?}");
}

// H14 C2: every SessionMeta field of the main session.

#[test]
fn h14_c2_summary_of_the_main_session() {
    let entry = main_entry();
    let meta = source().read_meta(&entry).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, MAIN));
    assert_eq!(meta.title.as_deref(), Some("Summarise notes"), "session/title wins over the first prompt");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None, "DeepSeek logs record no branch");
    assert_eq!(meta.models, ["deepseek-v4-flash"]);
    assert_eq!(meta.model(), Some("deepseek-v4-flash"));
    assert_eq!(meta.created_at_ms, t(0));
    assert_eq!(meta.updated_at_ms, t(8));
    assert_eq!(meta.message_count, 3, "one user prompt and two agent text runs");
    // The two responses are billed once each; the plugin-sourced user record is not a prompt.
    let usage =
        TokenUsage { input_tokens: 320, output_tokens: 50, cache_read_tokens: 100, cache_write_tokens: 0 };
    assert_eq!(meta.usage, usage);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(entry.location.path.clone()));
    assert_eq!(meta.stamp, entry.stamp);
}

// H14 C3: the transcript of the main session, item by item.

#[test]
fn h14_c3_transcript_of_the_main_session() {
    let loaded = source().load(&main_entry().location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("u-1"),
            text: "Read notes.txt and summarise it.".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought {
            id: MessageId::new("resp-1#thought"),
            text: "I should read the file.".into(),
        },
        TranscriptItem::AgentMessage { id: MessageId::new("resp-1#0"), text: "I'll read it.".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_1"),
            title: "read /home/dev/demo/notes.txt".into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "Alpha\nBeta".into() }],
            locations: vec![ToolLocation { path: "/home/dev/demo/notes.txt".into(), line: None }],
            raw_input: Some(json!({"file_path": "/home/dev/demo/notes.txt"})),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("resp-2#0"),
            text: "The file has two lines: Alpha and Beta.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
    ];
    assert_eq!(loaded.transcript.items, expected);
}

// H14 C6: the sessions root resolves from the environment.

#[test]
fn h14_c6_sessions_root_resolution() {
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    let root = |env: &SourceEnv| DeepSeekSource::new(env).sessions_root().map(Path::to_path_buf);
    assert_eq!(root(&home), Some(PathBuf::from("/home/dev/.dsh/sessions")));
    let dsh = home.clone().with_var("DSH_HOME", "/opt/dsh");
    assert_eq!(root(&dsh), Some(PathBuf::from("/opt/dsh/sessions")));
    let relocated = dsh.with_var("DEEPSEEK_ACP_SESSIONS_ROOT", "/srv/ds");
    assert_eq!(root(&relocated), Some(PathBuf::from("/srv/ds")));
    let blank = home.with_var("DEEPSEEK_ACP_SESSIONS_ROOT", "");
    assert_eq!(root(&blank), Some(PathBuf::from("/home/dev/.dsh/sessions")));
}

// H14 C8: the built-in registry finds the fixtures through the relocation variable.

#[test]
fn h14_c8_registry_finds_fixtures_through_the_variable() {
    let env = SourceEnv::new(None).with_var("DEEPSEEK_ACP_SESSIONS_ROOT", fixtures_root());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let source = registry.get(&AgentId::new(AGENT_ID)).expect("deepseek is registered");
    assert_eq!(source.scan().unwrap().len(), 3);
}

// H14 C4: unknown records, wrongly typed fields, invalid lines and a truncated last record.

#[test]
fn h14_c4_edge_session_loads_what_it_can() {
    let loaded = source().load(&entry("-home-dev-edge", EDGE, "session.jsonl").location).unwrap();
    // The bad line `{"type": "user/message", ... "time": 1`, the array `[1, 2]` and the cut last record.
    assert_eq!(loaded.skipped_lines, 3);
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("u-e1"),
            text: "hello".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage { id: MessageId::new("resp-e#0"), text: "hi".into() },
    ];
    assert_eq!(loaded.transcript.items, expected);
    assert_eq!(loaded.meta.message_count, 2);
    assert_eq!(loaded.meta.title.as_deref(), Some("hello"), "no session/title: the first prompt names it");
    assert_eq!(loaded.meta.usage, TokenUsage::default(), "a non-object usage counts nothing");
}

// H14 C5: every byte prefix of every fixture loads and summarises without panicking.

#[test]
fn h14_c5_every_prefix_loads_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("sessions");
    for file in [
        "-home-dev-demo/0b9a1c2e-5555-4a5b-8c9d-000000000005/session.v2.jsonl",
        "-home-dev-edge/0b9a1c2e-6666-4a5b-8c9d-000000000006/session.jsonl",
    ] {
        let bytes = std::fs::read(fixtures_root().join(file)).unwrap();
        for cut in 0..=bytes.len() {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes[..cut]).unwrap();
            let source = DeepSeekSource::with_sessions_root(&root);
            for entry in source.scan().unwrap() {
                let _ = source.read_meta(&entry);
                let _ = source.load(&entry.location);
            }
        }
    }
}

// H14 C7: read_meta and load describe the same session.

#[test]
fn h14_c7_read_meta_and_load_agree() {
    for (dir, session, file) in
        [("-home-dev-demo", MAIN, "session.v2.jsonl"), ("-home-dev-edge", EDGE, "session.jsonl")]
    {
        let entry = entry(dir, session, file);
        let meta = source().read_meta(&entry).unwrap().unwrap();
        let loaded = source().load(&entry.location).unwrap();
        assert_eq!(meta, loaded.meta, "{session}");
        assert_eq!(
            meta.message_count as usize,
            loaded
                .transcript
                .items
                .iter()
                .filter(|item| matches!(
                    item,
                    TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. }
                ))
                .count()
        );
    }
    let empty = entry("-home-dev-empty", EMPTY, "session.jsonl");
    assert!(source().read_meta(&empty).unwrap().is_none(), "no messages: not listed");
    let items = source().load(&empty.location).unwrap().transcript.items;
    assert_eq!(items, Vec::new());
}

// Compressed logs, written at test time: the same records as the plain fixture, one Zstandard frame per batch.

/// A temporary sessions root holding one compressed session, `<root>/-home-dev-zs/<id>/<file>`.
fn zstd_store(file: &str, frames: &[&[u8]]) -> (tempfile::TempDir, PathBuf, SourceLocation) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("sessions");
    let path = root.join("-home-dev-zs").join(MAIN).join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut out = Vec::new();
    for frame in frames {
        out.extend(zstd::encode_all(*frame, 0).unwrap());
    }
    std::fs::write(&path, out).unwrap();
    let location = SourceLocation::file(path);
    (dir, root, location)
}

// H14 C10 (and 9): a compressed generation reads like the plain one, and only the newest generation is listed.

#[test]
fn h14_c10_compressed_log_reads_like_the_plain_one() {
    let plain =
        std::fs::read(fixtures_root().join("-home-dev-demo").join(MAIN).join("session.v2.jsonl")).unwrap();
    let (_dir, root, location) = zstd_store("session.v3.jsonl.zstd", &[&plain]);
    let compressed_source = DeepSeekSource::with_sessions_root(&root);
    let entries = compressed_source.scan().unwrap();
    assert_eq!(entries.len(), 1, "generation 3 is the only log in the directory");
    assert_eq!(entries[0].location, location);
    let compressed = compressed_source.load(&location).unwrap();
    let reference = source().load(&main_entry().location).unwrap();
    assert_eq!(compressed.transcript, reference.transcript);
    assert_eq!(compressed.meta.title, reference.meta.title);
    assert_eq!(compressed.meta.usage, reference.meta.usage);
}

// H14 C11: a log cut inside its last frame keeps the complete frames before it.

#[test]
fn h14_c11_truncated_last_frame_keeps_earlier_frames() {
    let text =
        std::fs::read(fixtures_root().join("-home-dev-demo").join(MAIN).join("session.v2.jsonl")).unwrap();
    let lines: Vec<&[u8]> = text.split_inclusive(|&b| b == b'\n').collect();
    let (head, tail) = lines.split_at(4);
    let first: Vec<u8> = head.concat();
    let second: Vec<u8> = tail.concat();
    let mut frames = zstd::encode_all(first.as_slice(), 0).unwrap();
    let second_frame = zstd::encode_all(second.as_slice(), 0).unwrap();
    // Keep the whole first frame and cut the second one in half.
    frames.extend_from_slice(&second_frame[..second_frame.len() / 2]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/-home-dev-zs").join(MAIN).join("session.v2.jsonl.zstd");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, frames).unwrap();
    let source = DeepSeekSource::with_sessions_root(dir.path().join("sessions"));
    let loaded = source.load(&SourceLocation::file(path)).unwrap();
    // The first frame holds the first four lines: the header, the header request, the prompt and the plugin note.
    assert_eq!(
        loaded.transcript.items,
        vec![TranscriptItem::UserMessage {
            id: MessageId::new("u-1"),
            text: "Read notes.txt and summarise it.".into(),
            attachments: Vec::new()
        }]
    );
}

// H14 cap: a log that decompresses past 64 MiB is refused, not read into memory.

#[test]
fn h14_cap_oversized_decompression_is_refused() {
    let zeros = vec![0_u8; 65 * 1024 * 1024];
    let (_dir, root, location) = zstd_store("session.v2.jsonl.zstd", &[&zeros]);
    let source = DeepSeekSource::with_sessions_root(&root);
    let err = source.load(&location).unwrap_err();
    assert!(matches!(err, HistoryError::Unsupported { .. }), "{err:?}");
}
