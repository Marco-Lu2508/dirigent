//! The Claude Code source never panics on foreign data: truncated files, garbage and records whose fields have
//! unexpected types (docs/plans/P1-history-tasks.md, task H0, tests 9 to 11).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::Path;

use dirigent_history::sources::claude::ClaudeCodeSource;
use dirigent_history::{HistorySource, SourceLocation};
use support::{BASIC, EDGE, claude_fixtures, session_file};

/// Writes `bytes` as a session file in a fresh projects directory and loads it.
fn load_bytes(projects: &Path, name: &str, bytes: &[u8]) -> dirigent_history::LoadedSession {
    let path = projects.join("-tmp-x").join(format!("{name}.jsonl"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let source = ClaudeCodeSource::with_projects_dir(projects);
    let entry = source.scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap();
    source.read_meta(&entry).unwrap();
    source.load(&entry.location).unwrap()
}

#[test]
fn h0_9_every_truncation_of_the_fixtures_loads() {
    let dir = tempfile::tempdir().unwrap();
    for id in [BASIC, EDGE] {
        let bytes = std::fs::read(session_file(&claude_fixtures(), id)).unwrap();
        let full = load_bytes(dir.path(), "full", &bytes);
        let mut last_items = 0;
        for cut in (0..bytes.len()).step_by(13) {
            let loaded = load_bytes(dir.path(), "cut", &bytes[..cut]);
            assert!(loaded.transcript.items.len() <= full.transcript.items.len());
            assert!(loaded.meta.message_count <= full.meta.message_count);
            last_items = last_items.max(loaded.transcript.items.len());
        }
        assert!(last_items > 0, "long prefixes still produce items");
    }
}

#[test]
fn h0_10_garbage_and_wrongly_typed_fields_do_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let mut noise: Vec<u8> =
        (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13).to_le_bytes()[0]).collect();
    noise.extend_from_slice(b"\n{\"type\":\"user\"}\n");
    let loaded = load_bytes(dir.path(), "noise", &noise);
    assert!(loaded.transcript.items.is_empty(), "{:?}", loaded.transcript.items);

    let odd = [
        r#"{"type":"assistant","message":{"content":"plain string reply","usage":"nope","model":42,"id":7}}"#,
        r#"{"type":"assistant","message":{"content":[null,1,"x",{"type":"tool_use"},{"type":"thinking"}]}}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result"},{"type":"tool_result","tool_use_id":5}]}}"#,
        r#"{"type":"user","message":{"content":[{"type":"text","text":null},{"type":"image"}]},"uuid":3}"#,
        r#"{"type":"user","message":{"content":{"nested":true}},"timestamp":"not a time","cwd":17}"#,
        r#"{"type":"system","subtype":"compact_boundary","compactMetadata":"x","timestamp":-5}"#,
        r#"{"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","humanTurn":true}}"#,
        r#"{"type":"custom-title","customTitle":["not","text"]}"#,
        r#"{"type":"assistant","message":{"id":"m","model":"m1","usage":{"input_tokens":-1,"output_tokens":1e30}}}"#,
        r#"{"type":"user","uuid":"","message":{"content":"<command-name>no-slash</command-name>"}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":"TodoWrite","input":{"todos":"x"}}]}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"e","name":"Edit","input":[1,2]}]}}"#,
    ];
    let loaded = load_bytes(dir.path(), "odd", odd.join("\n").as_bytes());
    assert_eq!(loaded.skipped_lines, 0, "every line is valid JSON");
    assert_eq!(loaded.meta.message_count, 2, "the plain string reply and the image-only prompt");
    assert_eq!(loaded.meta.models, ["m1"]);
}

#[test]
fn h0_11_locate_maps_changes_to_session_files() {
    let projects = claude_fixtures();
    let source = ClaudeCodeSource::with_projects_dir(&projects);
    let session = session_file(&projects, BASIC);
    assert_eq!(source.locate(&session), Some(SourceLocation::file(&session)));
    let inside = projects.join("-home-dev-demo").join(BASIC).join("subagents/agent-a1b2c3.jsonl");
    assert_eq!(
        source.locate(&inside),
        Some(SourceLocation::file(&session)),
        "sub-agent files belong to their session"
    );
    assert_eq!(source.locate(&projects.join("-home-dev-demo")), None, "a project directory: rescan");
    assert_eq!(source.locate(&projects.join("-home-dev-demo/notes.txt")), None);
    assert_eq!(source.locate(Path::new("/elsewhere/x.jsonl")), None);
}
