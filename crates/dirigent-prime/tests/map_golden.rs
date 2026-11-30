//! Golden tests: recorded fixtures replayed through the mapper. `UPDATE_GOLDEN=1 cargo test -p dirigent-prime
//! --test map_golden` rewrites `tests/golden/*.json`; see `tests/golden/README.md` before doing that.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use dirigent_prime::map::{MapState, map_attach, map_event, own_prompt};
use dirigent_prime::wire::{AttachData, Inbound, parse_line};
use dirigent_types::{SessionEventKind, TranscriptItem};
use serde_json::{Value, json};

fn path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// Replays a recorded session through one mapper: our prompts, the attach response and every session event.
fn replay(name: &str) -> Vec<SessionEventKind> {
    let text = fs::read_to_string(path(&format!("tests/fixtures/{name}.jsonl"))).expect("fixture");
    let mut state = MapState::new("a5e3daa7c31b");
    let mut out = Vec::new();
    for line in text.lines() {
        let row: Value = serde_json::from_str(line).expect("json line");
        let frame = &row["frame"];
        if row["dir"] == "out" {
            if frame["command"]["type"] == "prompt" {
                let message = frame["command"]["message"].as_str().expect("prompt text");
                out.extend(own_prompt(&mut state, message));
            }
            continue;
        }
        match parse_line(&frame.to_string()).expect("inbound frame") {
            Inbound::Response(r) if r.command == "attach" && r.success => {
                let data: AttachData = serde_json::from_value(r.data).expect("attach data");
                out.extend(map_attach(&mut state, &data.snapshot, &data.replay));
            }
            Inbound::SessionEvent(f) => out.extend(map_event(&mut state, &f.event)),
            _ => {}
        }
    }
    out
}

fn check_golden(name: &str, actual: &Value) {
    let file = path(&format!("tests/golden/{name}.json"));
    let rendered = format!("{}\n", serde_json::to_string_pretty(actual).expect("render"));
    if std::env::var("UPDATE_GOLDEN").is_ok() {
        fs::write(&file, rendered).expect("write golden");
        return;
    }
    let expected = fs::read_to_string(&file).expect("golden exists; run with UPDATE_GOLDEN=1 to create it");
    assert_eq!(rendered, expected, "{name} drifted; see tests/golden/README.md");
}

#[test]
fn s1_fixture_maps_to_the_golden() {
    let events = replay("s1-basics");
    check_golden("s1", &serde_json::to_value(&events).expect("serialise"));
}

#[test]
fn s1_mapped_twice_gives_identical_events() {
    assert_eq!(replay("s1-basics"), replay("s1-basics"));
}

#[test]
fn s1_golden_has_the_expected_shape() {
    let events = replay("s1-basics");
    let kinds: Vec<&str> = events
        .iter()
        .map(|e| match e {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { .. }) => "user",
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(_)) => "tool",
            SessionEventKind::ToolCallUpdated(_) => "tool_update",
            SessionEventKind::AgentMessageChunk { .. } => "chunk",
            SessionEventKind::StateChanged(_) => "state",
            SessionEventKind::TurnEnded { .. } => "turn_ended",
            _ => "other",
        })
        .collect();
    let user = kinds.iter().filter(|k| **k == "user").count();
    assert_eq!(user, 1, "the echo of our own prompt is not repeated: {kinds:?}");
    assert_eq!(kinds.iter().filter(|k| **k == "chunk").count(), 1, "text without deltas is emitted once");
    assert_eq!(kinds.iter().filter(|k| **k == "turn_ended").count(), 1);
    let tool = events.iter().find_map(|e| match e {
        SessionEventKind::ItemAdded(TranscriptItem::ToolCall(c)) => Some(c),
        _ => None,
    });
    let tool = tool.expect("tool call item");
    assert_eq!(tool.raw_input, Some(json!({"command": "ls"})), "tool arguments reach the item");
    let result = events.iter().find_map(|e| match e {
        SessionEventKind::ToolCallUpdated(u) if u.content.is_some() => Some(u),
        _ => None,
    });
    assert!(result.is_some(), "the tool result text reaches an update");
}

/// Concatenated chunk text per block id, in emission order.
fn chunk_text(events: &[SessionEventKind]) -> BTreeMap<String, String> {
    let mut by_id: BTreeMap<String, String> = BTreeMap::new();
    for event in events {
        if let SessionEventKind::AgentMessageChunk { id, text } = event {
            by_id.entry(id.0.clone()).or_default().push_str(text);
        }
    }
    by_id
}

/// Full text of every assistant `message_end` block in the fixture, keyed `m<n>.<k>` in order.
fn final_texts(name: &str) -> BTreeMap<String, String> {
    let text = fs::read_to_string(path(&format!("tests/fixtures/{name}.jsonl"))).expect("fixture");
    let mut n = 0;
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let row: Value = serde_json::from_str(line).expect("json");
        let event = &row["frame"]["event"];
        if event["type"] == "message_end" && event["message"]["role"] == "assistant" {
            n += 1;
            if let Some(blocks) = event["message"]["content"].as_array() {
                for (k, b) in blocks.iter().enumerate() {
                    if b["type"] == "text" {
                        out.insert(
                            format!("prime:a5e3daa7c31b:m{n}.{k}"),
                            b["text"].as_str().unwrap().to_owned(),
                        );
                    }
                }
            }
        }
    }
    out
}

#[test]
fn s4_faux_deltas_concatenate_to_the_final_message_text() {
    let chunks = chunk_text(&replay("s4-faux"));
    let finals = final_texts("s4-faux");
    assert!(!finals.is_empty(), "S4 has assistant text");
    for (id, full) in finals.iter().filter(|(_, t)| !t.is_empty()) {
        assert_eq!(chunks.get(id), Some(full), "chunks of {id} must add up to the final text");
    }
}

#[test]
fn s1_scripted_text_without_deltas_is_emitted_once_at_message_end() {
    let chunks = chunk_text(&replay("s1-basics"));
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks.values().next().map(String::as_str), Some("first answer"));
}

/// The recorded S1 attach response decodes into the snapshot types, and the recorded tool events keep the
/// arguments and the result that the wire mirror used to drop.
#[test]
fn recorded_attach_frame_and_tool_events_decode_fully() {
    let text = fs::read_to_string(path("tests/fixtures/s1-basics.jsonl")).expect("fixture");
    let mut attach = None;
    let (mut start, mut end) = (None, None);
    for line in text.lines() {
        let row: Value = serde_json::from_str(line).expect("json");
        match parse_line(&row["frame"].to_string()).expect("frame") {
            Inbound::Response(r) if r.command == "attach" => attach = Some(r.data),
            Inbound::SessionEvent(f) => match f.event {
                e @ dirigent_prime::wire::EventWire::ToolExecutionStart { .. } => start = Some(e),
                e @ dirigent_prime::wire::EventWire::ToolExecutionEnd { .. } => end = Some(e),
                _ => {}
            },
            _ => {}
        }
    }
    let data: AttachData = serde_json::from_value(attach.expect("attach response")).expect("attach data");
    assert_eq!(data.active_session_id, "a5e3daa7c31b");
    assert_eq!(data.replay.status, "complete");
    assert_eq!(data.snapshot.state.thinking_level.as_deref(), Some("default"));
    assert_eq!(data.snapshot.state.available_thinking_levels, vec!["off".to_owned()]);
    assert_eq!(data.snapshot.last_event_cursor.generation, "343ea9187e4a");
    assert!(data.snapshot.state.goal.is_some() && data.snapshot.messages.is_empty());
    assert!(!data.snapshot.is_streaming());
    let dirigent_prime::wire::EventWire::ToolExecutionStart { args, tool_name, .. } = start.expect("start")
    else {
        unreachable!()
    };
    assert_eq!((tool_name.as_str(), args), ("bash", json!({"command": "ls"})));
    let dirigent_prime::wire::EventWire::ToolExecutionEnd { result, is_error, .. } = end.expect("end") else {
        unreachable!()
    };
    assert!(!is_error);
    assert_eq!(result["content"][0]["text"], "a.txt");
}
