// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `OpenCode` source: edge data (C4), truncation (C5), store location (C6), the registry (C8), `file` and `patch`
//! parts, and the 2.x store (docs/plans/P1-history-parsers-db.md, H15).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::collections::HashMap;
use std::path::PathBuf;

use dirigent_history::sources::opencode::{AGENT_ID, OpencodeSource};
use dirigent_history::{HistorySource, SourceEnv, SourceLocation, SourceRegistry};
use dirigent_types::{AgentId, NoticeLevel, ToolCallStatus, ToolContent, ToolKind, TranscriptItem};
use support::opencode_db::{ROOT, build};
use support::opencode_v2_db::{RAW, V2_ROOT, build_raw, build_v2};

/// Messages and parts with unknown fields and kinds, wrong types, a row that is not JSON and a truncated last part.
fn edge_rows() -> (Vec<&'static str>, Vec<(usize, &'static str)>) {
    let messages = vec![
        r#"{"role":"user","mystery":{"a":1}}"#,
        r#"{"role":"assistant","modelID":7,"tokens":"many","error":"not an object"}"#,
        r#"{"role":"system","modelID":"ignored"}"#,
        "not json at all",
        r#"{"role":"assistant","modelID":"model-e","tokens":{"input":"x","output":3,"cache":[]},"error":{"name":"ApiError"}}"#,
    ];
    let parts = vec![
        (0, r#"{"type":"text","text":"Edge prompt","extra":true}"#),
        (1, r#"{"type":"step-start","snapshot":"s"}"#),
        (1, r#"{"type":"text","text":5}"#),
        (1, r#"{"type":"reasoning"}"#),
        (1, r#"{"type":"tool","callID":9,"tool":"read","state":{"status":"completed"}}"#),
        (
            1,
            r#"{"type":"tool","callID":"e1","tool":"edit","state":{"status":"completed","input":[1,2],"output":"ok"}}"#,
        ),
        (1, r#"{"type":"future-kind","anything":[null]}"#),
        (1, r#"{"type":"text","text":"Edge reply"}"#),
        (4, r#"{"type":"text","text":"cut off here"#),
    ];
    (messages, parts)
}

#[test]
fn h15_c4_edge_rows_load_with_the_expected_items_and_skips() {
    let dir = tempfile::tempdir().unwrap();
    let (messages, parts) = edge_rows();
    let db = build_raw(dir.path(), &messages, &parts);
    let loaded = OpencodeSource::with_db_path(&db).load(&SourceLocation::entry(&db, RAW)).unwrap();
    let items = &loaded.transcript.items;
    assert!(
        matches!(&items[0], TranscriptItem::UserMessage { text, .. } if text == "Edge prompt"),
        "{items:?}"
    );
    assert!(
        matches!(&items[1], TranscriptItem::ToolCall(call)
        if call.id.as_str() == "e1" && call.kind == ToolKind::Edit && call.status == ToolCallStatus::Completed
            && call.content == vec![ToolContent::Text { text: "ok".to_owned() }]),
        "{items:?}"
    );
    assert!(
        matches!(&items[2], TranscriptItem::AgentMessage { text, .. } if text == "Edge reply"),
        "{items:?}"
    );
    assert!(
        matches!(&items[3], TranscriptItem::Notice { level: NoticeLevel::Error, text } if text == "ApiError")
    );
    assert_eq!(items.len(), 4, "{items:?}");
    assert_eq!(loaded.skipped_lines, 2, "the row that is not JSON and the truncated part");
    assert_eq!(loaded.meta.models, vec!["model-e".to_owned()]);
    assert_eq!(loaded.meta.usage.output_tokens, 3);
    assert_eq!(loaded.meta.usage.input_tokens, 0);
}

/// Loads and summarises every session of `db`; an unreadable database is an error, never a panic.
fn read_all(db: &std::path::Path) -> Option<usize> {
    let source = OpencodeSource::with_db_path(db);
    let entries = source.scan().ok()?;
    let mut items = 0;
    for entry in &entries {
        let _ = source.read_meta(entry);
        if let Ok(loaded) = source.load(&entry.location) {
            items += loaded.transcript.items.len();
        }
    }
    Some(items)
}

#[test]
fn h15_c5_every_byte_prefix_of_every_fixture_loads_without_panic() {
    let keep = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let (messages, parts) = edge_rows();
    let fixtures: Vec<(PathBuf, usize)> = ["full", "no-parts", "v2", "edge"]
        .iter()
        .map(|name| {
            let dir = keep.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let db = match *name {
                "full" => build(&dir, true),
                "no-parts" => build(&dir, false),
                "v2" => build_v2(&dir),
                _ => build_raw(&dir, &messages, &parts),
            };
            let items = read_all(&db).expect("the whole file reads");
            (db, items)
        })
        .collect();
    assert!(fixtures.iter().filter(|(_, items)| *items > 0).count() >= 3, "fixtures produce items");
    let prefix = work.path().join("prefix.db");
    for (db, whole) in &fixtures {
        let bytes = std::fs::read(db).unwrap();
        let mut longest = 0;
        for cut in (0..=bytes.len()).step_by(13).chain([bytes.len()]) {
            std::fs::write(&prefix, &bytes[..cut]).unwrap();
            if let Some(items) = read_all(&prefix) {
                assert!(items <= *whole, "a prefix never invents items");
                longest = longest.max(items);
            }
        }
        assert_eq!(longest, *whole, "the complete file reads fully");
    }
}

#[test]
fn h15_c5_every_character_prefix_of_a_row_loads_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let (messages, parts) = edge_rows();
    let db = build_raw(dir.path(), &["{}"], &[(0, "{}")]);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let chars = |text: &str| -> Vec<String> {
        text.char_indices().map(|(at, _)| text[..at].to_owned()).chain([text.to_owned()]).collect()
    };
    for message in &messages {
        for cut in chars(message) {
            conn.execute("UPDATE message SET data = ?1", [&cut]).unwrap();
            assert!(read_all(&db).is_some());
        }
    }
    conn.execute("UPDATE message SET data = ?1", [r#"{"role":"assistant","modelID":"m"}"#]).unwrap();
    for (_, part) in &parts {
        for cut in chars(part) {
            conn.execute("UPDATE part SET data = ?1", [&cut]).unwrap();
            assert!(read_all(&db).is_some());
        }
    }
}

fn env_in(home: &str) -> SourceEnv {
    SourceEnv::new(Some(PathBuf::from(home)))
}

#[test]
fn h15_c6_store_resolves_from_the_environment() {
    let db = |env: &SourceEnv| OpencodeSource::new(env).db_path().map(std::path::Path::to_path_buf);
    assert_eq!(db(&env_in("/home/dev")), Some("/home/dev/.local/share/opencode/opencode.db".into()));
    let xdg = env_in("/home/dev").with_var("XDG_DATA_HOME", "/data");
    assert_eq!(db(&xdg), Some("/data/opencode/opencode.db".into()));
    let tilde = env_in("/home/dev").with_var("XDG_DATA_HOME", "~/share");
    assert_eq!(db(&tilde), Some("/home/dev/share/opencode/opencode.db".into()));
    let blank = env_in("/home/dev").with_var("XDG_DATA_HOME", "");
    assert_eq!(db(&blank), Some("/home/dev/.local/share/opencode/opencode.db".into()));
    let named = xdg.clone().with_var("OPENCODE_DB", "other.db");
    assert_eq!(db(&named), Some("/data/opencode/other.db".into()));
    let absolute = xdg.clone().with_var("OPENCODE_DB", "/elsewhere/oc.db");
    assert_eq!(db(&absolute), Some("/elsewhere/oc.db".into()));
    let empty = xdg.with_var("OPENCODE_DB", "");
    assert_eq!(db(&empty), Some("/data/opencode/opencode.db".into()), "an empty name is ignored");
    assert_eq!(
        OpencodeSource::new(&SourceEnv::new(None)).db_path().map(|p| p.ends_with("opencode.db")),
        Some(true)
    );
}

#[test]
fn h15_c8_builtin_registry_finds_the_fixtures_through_xdg_data_home() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("xdg");
    std::fs::create_dir_all(data.join("opencode")).unwrap();
    build(&data.join("opencode"), true);
    let env = env_in(dir.path().join("no-home").to_str().unwrap()).with_var("XDG_DATA_HOME", &data);
    let registry = SourceRegistry::with_builtin_sources(&env);
    let id = AgentId::new(AGENT_ID);
    assert!(registry.agent_ids().contains(&id));
    let results = registry.refresh_all(&HashMap::new(), 2);
    let (_, found) = results.into_iter().find(|(agent, _)| *agent == id).unwrap();
    let found = found.unwrap();
    let mut ids: Vec<String> = found.changed.iter().map(|meta| meta.key.native_id.clone()).collect();
    ids.sort();
    assert_eq!(ids, vec!["ses_child", ROOT]);
    let empty: Vec<_> = found.empty.iter().filter_map(|entry| entry.location.entry.as_deref()).collect();
    assert_eq!(empty, vec!["ses_empty"], "a session without messages is empty, not changed");
}

#[test]
fn h15_14_file_parts_read_as_references_and_patch_parts_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let messages = [r#"{"role":"user"}"#, r#"{"role":"assistant","modelID":"m"}"#];
    let parts = [
        (0, r#"{"type":"text","text":"Look at these"}"#),
        (0, r#"{"type":"file","filename":"a.rs","source":{"path":"src/a.rs"}}"#),
        (0, r#"{"type":"file","filename":"  b.rs  "}"#),
        (0, r#"{"type":"file","filename":"   "}"#),
        (0, r#"{"type":"file","mime":"image/png"}"#),
        (1, r#"{"type":"patch","hash":"h","files":["/x/y.rs"]}"#),
        (1, r#"{"type":"text","text":"Edited."}"#),
        (1, r#"{"type":"patch","hash":"h2","files":["/x/z.rs"]}"#),
    ];
    let db = build_raw(dir.path(), &messages, &parts);
    let loaded = OpencodeSource::with_db_path(&db).load(&SourceLocation::entry(&db, RAW)).unwrap();
    let texts: Vec<&str> = loaded
        .transcript
        .items
        .iter()
        .map(|item| match item {
            TranscriptItem::UserMessage { text, .. } | TranscriptItem::AgentMessage { text, .. } => {
                text.as_str()
            }
            other => panic!("unexpected item {other:?}"),
        })
        .collect();
    assert_eq!(
        texts,
        vec!["Look at these\n\n@src/a.rs\n\n@b.rs", "Edited."],
        "the source path wins; no patch text"
    );
    assert_eq!(loaded.meta.message_count, 2);
}

#[test]
fn h15_15_the_2x_store_loads_like_the_1x_one() {
    let dir = tempfile::tempdir().unwrap();
    let db = build_v2(dir.path());
    let source = OpencodeSource::with_db_path(&db);
    let entries = source.scan().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].location, SourceLocation::entry(&db, V2_ROOT));
    assert_eq!(entries[0].stamp.len, 3, "user and assistant rows only");
    assert_eq!(entries[0].stamp.modified_ms, 900);
    let loaded = source.load(&entries[0].location).unwrap();
    let meta = &loaded.meta;
    assert_eq!(meta.title.as_deref(), Some("Add a flag"));
    assert_eq!(meta.cwd.as_deref(), Some("/work/app"));
    assert_eq!(meta.models, vec!["model-y".to_owned(), "model-z".to_owned()]);
    assert_eq!(meta.message_count, 3);
    assert_eq!(meta.stamp, entries[0].stamp);
    assert_eq!(
        (
            meta.usage.input_tokens,
            meta.usage.output_tokens,
            meta.usage.cache_read_tokens,
            meta.usage.cache_write_tokens
        ),
        (50, 8 + 5 + 2, 2, 1),
        "reasoning counts as output"
    );
    assert_eq!(source.read_meta(&entries[0]).unwrap().as_ref(), Some(meta));
    let items = &loaded.transcript.items;
    assert!(
        matches!(&items[0], TranscriptItem::UserMessage { text, .. } if text == "Add a flag\n\n@cli.rs"),
        "{items:?}"
    );
    assert!(
        matches!(&items[1], TranscriptItem::AgentMessage { text, .. } if text == "Adding it."),
        "session_part first"
    );
    assert!(
        matches!(&items[2], TranscriptItem::Thought { text, .. } if text == "Where is the parser?"),
        "{items:?}"
    );
    assert!(
        matches!(&items[3], TranscriptItem::ToolCall(call) if call.id.as_str() == "t1"
        && call.kind == ToolKind::Edit
        && call.locations.first().map(|l| l.path.as_str()) == Some("/work/app/cli.rs")
        && call.content == vec![ToolContent::Diff {
            path: "/work/app/cli.rs".to_owned(), old_text: Some("x".to_owned()), new_text: "y".to_owned() }]),
        "{items:?}"
    );
    assert!(
        matches!(&items[4], TranscriptItem::Notice { text, .. } if text == "Context compacted"),
        "{items:?}"
    );
    assert!(
        matches!(&items[5], TranscriptItem::ToolCall(call) if call.id.as_str() == "sh1"
        && call.kind == ToolKind::Execute && call.status == ToolCallStatus::Completed),
        "{items:?}"
    );
    assert!(matches!(&items[6], TranscriptItem::AgentMessage { text, .. } if text == "Done."), "{items:?}");
    assert_eq!(items.len(), 7, "the synthetic notice is not shown: {items:?}");
}
