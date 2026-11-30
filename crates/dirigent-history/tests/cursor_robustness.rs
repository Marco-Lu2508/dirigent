//! Robustness and remaining-behaviour tests for the Cursor source (H17): a cyclic blob graph terminates (test 11),
//! bad records are skipped and the rest loads (C4), every truncation loads without panicking (C5), and the `!` shell
//! turn and the read and edit tool calls read as expected. Stores are built at test time by `support::cursor_db`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::cursor::CursorSource;
use dirigent_history::{HistorySource, LoadedSession, SourceLocation};
use dirigent_types::{
    MessageId, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::cursor_db::{Blobs, blob_id, chat_json, put_bytes, put_int, put_str, root_state, write_store};

/// Where the synthetic chat store lives below a config directory.
fn store_at(dir: &Path) -> PathBuf {
    dir.join("chats").join("bb").join("chat-r").join("store.db")
}

/// Writes a store with the given root turns and blobs, then loads its only session.
fn load(dir: &Path, turns: &[Vec<u8>], blobs: Blobs) -> LoadedSession {
    let store = store_at(dir);
    let root_id = blob_id(250);
    let mut all = blobs;
    all.push((root_id.clone(), root_state(turns)));
    write_store(&store, &chat_json(None, &root_id, false), &all);
    CursorSource::with_config_dir(dir).load(&SourceLocation::file(&store)).unwrap()
}

/// A tool step (`AssistantMessage`-style field 2) calling variant `number` with `path` as its argument and an
/// optional result message.
fn tool_step(number: u32, id: &str, path: &str, result: Option<Vec<u8>>) -> Vec<u8> {
    let mut args = Vec::new();
    put_str(&mut args, 1, path);
    let mut payload = Vec::new();
    put_bytes(&mut payload, 1, &args);
    if let Some(result) = result {
        put_bytes(&mut payload, 2, &result);
    }
    let mut body = Vec::new();
    put_str(&mut body, 57, id);
    put_bytes(&mut body, number, &payload);
    let mut step = Vec::new();
    put_bytes(&mut step, 2, &body);
    step
}

/// Test 11: a blob that refers to itself, and a turn listed twice, read each blob once and terminate. What was read
/// before the repeat stays; repeats are not counted as skipped.
#[test]
fn cursor_11_a_blob_cycle_terminates_and_keeps_what_was_read() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, prompt, text) = (blob_id(1), blob_id(2), blob_id(3));
    let mut agent = Vec::new();
    put_bytes(&mut agent, 1, &prompt);
    put_bytes(&mut agent, 2, &turn);
    put_bytes(&mut agent, 2, &text);
    put_bytes(&mut agent, 2, &turn);
    let mut turn_blob = Vec::new();
    put_bytes(&mut turn_blob, 1, &agent);
    let mut prompt_msg = Vec::new();
    put_str(&mut prompt_msg, 1, "Loop me");
    let mut step_text = Vec::new();
    put_str(&mut step_text, 1, "Done.");
    let mut step_blob = Vec::new();
    put_bytes(&mut step_blob, 1, &step_text);

    let loaded = load(
        dir.path(),
        &[turn.clone(), turn.clone()],
        vec![(turn, turn_blob), (prompt, prompt_msg), (text, step_blob)],
    );
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("cursor-turn-0-user"),
                text: "Loop me".to_owned(),
                attachments: Vec::new(),
            },
            TranscriptItem::AgentMessage {
                id: MessageId::new("cursor-turn-0-step-1-text"),
                text: "Done.".to_owned(),
            },
        ]
    );
    assert_eq!(loaded.skipped_lines, 0, "a repeated blob is not a skipped record");
}

/// C4: an unknown step kind, a wrongly typed field, a malformed blob and a missing blob. The bad blobs are skipped
/// and counted, and the rest of the conversation loads.
#[test]
fn cursor_c4_bad_records_are_skipped_and_the_rest_loads() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, prompt) = (blob_id(10), blob_id(11));
    let (unknown, malformed, missing, text) = (blob_id(12), blob_id(13), blob_id(14), blob_id(15));
    let mut agent = Vec::new();
    put_bytes(&mut agent, 1, &prompt);
    for step in [&unknown, &malformed, &missing, &text] {
        put_bytes(&mut agent, 2, step);
    }
    let mut turn_blob = Vec::new();
    put_bytes(&mut turn_blob, 1, &agent);
    let mut prompt_msg = Vec::new();
    put_str(&mut prompt_msg, 1, "Edge prompt");
    // An unknown step kind with a wrongly typed field 1 (a varint, not bytes) and an unknown field 9.
    let mut unknown_step = Vec::new();
    put_int(&mut unknown_step, 1, 7);
    put_int(&mut unknown_step, 9, 1);
    let malformed_step = vec![0x0a, 0xff, 0xff];
    let mut kept = Vec::new();
    put_str(&mut kept, 1, "Kept.");
    let mut text_step = Vec::new();
    put_bytes(&mut text_step, 1, &kept);

    let loaded = load(
        dir.path(),
        std::slice::from_ref(&turn),
        vec![
            (turn.clone(), turn_blob),
            (prompt, prompt_msg),
            (unknown, unknown_step),
            (malformed, malformed_step),
            (text, text_step),
        ],
    );
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("cursor-turn-0-user"),
                text: "Edge prompt".to_owned(),
                attachments: Vec::new(),
            },
            TranscriptItem::AgentMessage {
                id: MessageId::new("cursor-turn-0-step-3-text"),
                text: "Kept.".to_owned(),
            },
        ]
    );
    assert_eq!(loaded.skipped_lines, 2, "the malformed and the missing blob are skipped, nothing else");
}

/// C5: every 13th byte prefix of a store loads and summarises without panicking, and never yields more items than
/// the whole store.
#[test]
fn cursor_c5_every_prefix_loads_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, prompt, text) = (blob_id(20), blob_id(21), blob_id(22));
    let mut agent = Vec::new();
    put_bytes(&mut agent, 1, &prompt);
    put_bytes(&mut agent, 2, &text);
    let mut turn_blob = Vec::new();
    put_bytes(&mut turn_blob, 1, &agent);
    let mut prompt_msg = Vec::new();
    put_str(&mut prompt_msg, 1, "Prefix prompt");
    let mut step_text = Vec::new();
    put_str(&mut step_text, 1, "Prefix answer.");
    let mut step_blob = Vec::new();
    put_bytes(&mut step_blob, 1, &step_text);
    let full = load(
        dir.path(),
        std::slice::from_ref(&turn),
        vec![(turn.clone(), turn_blob), (prompt, prompt_msg), (text, step_blob)],
    );
    let bytes = std::fs::read(store_at(dir.path())).unwrap();

    let cut_dir = tempfile::tempdir().unwrap();
    for cut in (0..bytes.len()).step_by(13) {
        let path = store_at(cut_dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes[..cut]).unwrap();
        let source = CursorSource::with_config_dir(cut_dir.path());
        for entry in source.scan().unwrap() {
            let _ = source.read_meta(&entry);
            if let Ok(loaded) = source.load(&entry.location) {
                assert!(loaded.transcript.items.len() <= full.transcript.items.len(), "prefix {cut}");
            }
        }
    }
    assert_eq!(full.transcript.items.len(), 2);
}

/// A `!` shell turn is a user line `! <command>` and a shell call that completes with its output.
#[test]
fn cursor_shell_turn_is_a_user_line_and_a_shell_call() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, cmd, out) = (blob_id(30), blob_id(31), blob_id(32));
    let mut shell = Vec::new();
    put_bytes(&mut shell, 1, &cmd);
    put_bytes(&mut shell, 2, &out);
    let mut turn_blob = Vec::new();
    put_bytes(&mut turn_blob, 2, &shell);
    let mut cmd_msg = Vec::new();
    put_str(&mut cmd_msg, 1, "ls /");
    let mut out_msg = Vec::new();
    put_str(&mut out_msg, 1, "bin");
    put_int(&mut out_msg, 3, 0);

    let loaded = load(
        dir.path(),
        std::slice::from_ref(&turn),
        vec![(turn.clone(), turn_blob), (cmd, cmd_msg), (out, out_msg)],
    );
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("cursor-turn-0-user"),
                text: "! ls /".to_owned(),
                attachments: Vec::new(),
            },
            TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new("cursor-shell-0"),
                title: "ls /".to_owned(),
                kind: ToolKind::Execute,
                status: ToolCallStatus::Completed,
                content: vec![ToolContent::Text { text: "bin".to_owned() }],
                locations: Vec::new(),
                raw_input: Some(json!({ "command": "ls /" })),
            }),
        ]
    );
}

/// A `!` shell turn whose command exits 2 is a failed shell call; its output stays in the transcript.
#[test]
fn cursor_shell_nonzero_exit_fails_the_call() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, cmd, out) = (blob_id(60), blob_id(61), blob_id(62));
    let mut shell = Vec::new();
    put_bytes(&mut shell, 1, &cmd);
    put_bytes(&mut shell, 2, &out);
    let mut turn_blob = Vec::new();
    put_bytes(&mut turn_blob, 2, &shell);
    let mut cmd_msg = Vec::new();
    put_str(&mut cmd_msg, 1, "false");
    let mut out_msg = Vec::new();
    put_str(&mut out_msg, 2, "boom");
    put_int(&mut out_msg, 3, 2);

    let loaded = load(
        dir.path(),
        std::slice::from_ref(&turn),
        vec![(turn.clone(), turn_blob), (cmd, cmd_msg), (out, out_msg)],
    );
    let call = loaded
        .transcript
        .items
        .iter()
        .find_map(|item| match item {
            TranscriptItem::ToolCall(call) => Some(call.clone()),
            _ => None,
        })
        .expect("the shell call is in the transcript");
    assert_eq!(call.status, ToolCallStatus::Failed, "exit code 2 fails the call");
    assert_eq!(call.content, vec![ToolContent::Text { text: "boom".to_owned() }]);
}

/// A read and an edit tool call: their titles, kinds, locations and results.
#[test]
fn cursor_read_and_edit_tool_calls_read_as_expected() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, prompt, text) = (blob_id(40), blob_id(41), blob_id(42));
    let (read, edit) = (blob_id(43), blob_id(44));
    let mut read_result = Vec::new();
    let mut read_success = Vec::new();
    put_str(&mut read_success, 1, "fn main() {}");
    put_bytes(&mut read_result, 1, &read_success);
    let mut edit_result = Vec::new();
    put_bytes(&mut edit_result, 1, &[]);

    let mut agent = Vec::new();
    put_bytes(&mut agent, 1, &prompt);
    for step in [&read, &edit, &text] {
        put_bytes(&mut agent, 2, step);
    }
    let mut turn_blob = Vec::new();
    put_bytes(&mut turn_blob, 1, &agent);
    let mut prompt_msg = Vec::new();
    put_str(&mut prompt_msg, 1, "Read it");
    let mut kept = Vec::new();
    put_str(&mut kept, 1, "Changed.");
    let mut text_step = Vec::new();
    put_bytes(&mut text_step, 1, &kept);

    let blobs = vec![
        (turn.clone(), turn_blob),
        (prompt, prompt_msg),
        (read, tool_step(8, "r-1", "src/a.rs", Some(read_result))),
        (edit, tool_step(12, "e-1", "src/a.rs", Some(edit_result))),
        (text, text_step),
    ];
    let loaded = load(dir.path(), &[turn], blobs);
    let path = |p: &str| vec![ToolLocation { path: p.to_owned(), line: None }];
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("cursor-turn-0-user"),
                text: "Read it".to_owned(),
                attachments: Vec::new(),
            },
            TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new("r-1"),
                title: "Read src/a.rs".to_owned(),
                kind: ToolKind::Read,
                status: ToolCallStatus::Completed,
                content: vec![ToolContent::Text { text: "fn main() {}".to_owned() }],
                locations: path("src/a.rs"),
                raw_input: Some(json!({ "file_path": "src/a.rs" })),
            }),
            TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new("e-1"),
                title: "Edit src/a.rs".to_owned(),
                kind: ToolKind::Edit,
                status: ToolCallStatus::Completed,
                content: Vec::new(),
                locations: path("src/a.rs"),
                raw_input: Some(json!({ "file_path": "src/a.rs" })),
            }),
            TranscriptItem::AgentMessage {
                id: MessageId::new("cursor-turn-0-step-2-text"),
                text: "Changed.".to_owned(),
            },
        ]
    );
}
