//! Parser tests against the recorded T1 fixtures and against malformed input. No network, no real models.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_prime::wire::{
    BlockWire, ContentWire, ErrorCode, EventWire, Hello, Inbound, WireError, decode_messages, limit,
    parse_event, parse_line,
};
use serde_json::{Value, json};

/// Frame types that may legitimately parse as `Other`. Empty on purpose: every frame in the fixtures is typed.
const KNOWN_OTHER_FRAMES: &[&str] = &[];

fn fixture_files() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .expect("fixture dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    files.sort();
    files
}

/// The `frame` values of all `dir:"in"` lines of all fixtures.
fn inbound_frames() -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for path in fixture_files() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        for line in fs::read_to_string(&path).expect("read fixture").lines() {
            let v: Value = serde_json::from_str(line).expect("fixture line is JSON");
            if v["dir"] == "in" {
                out.push((name.clone(), v["frame"].clone()));
            }
        }
    }
    out
}

#[test]
fn every_inbound_fixture_line_parses() {
    let frames = inbound_frames();
    assert_eq!(frames.len(), 280, "the seven T1 fixtures hold 280 inbound lines");
    for (file, frame) in frames {
        let line = frame.to_string();
        let parsed = parse_line(&line).unwrap_or_else(|e| panic!("{file}: {e}: {line}"));
        if let Inbound::Other { kind } = &parsed {
            assert!(
                KNOWN_OTHER_FRAMES.contains(&kind.as_str()),
                "{file}: frame type {kind:?} parsed as Other and is not in KNOWN_OTHER_FRAMES"
            );
        }
    }
}

#[test]
fn every_fixture_session_event_maps_to_a_typed_event() {
    let mut seen = 0;
    for (file, frame) in inbound_frames() {
        if frame["type"] != "session_event" {
            continue;
        }
        seen += 1;
        let event = parse_event(&frame["event"]);
        assert!(
            !matches!(event, EventWire::Other { .. }),
            "{file}: session_event {} parsed as Other",
            frame["event"]["type"]
        );
    }
    assert!(seen > 100, "expected many session_event frames, found {seen}");
}

#[test]
fn daemon_hello_in_every_fixture_is_compatible() {
    let mut hellos = 0;
    for (_, frame) in inbound_frames() {
        if frame["type"] != "daemon_hello" {
            continue;
        }
        hellos += 1;
        let Inbound::Hello(hello) = parse_line(&frame.to_string()).expect("hello parses") else {
            panic!("daemon_hello did not parse as Hello");
        };
        assert!(hello.is_compatible());
        assert_eq!(hello.protocol.version, 7);
    }
    assert!(hellos >= 7, "every fixture starts with a hello, found {hellos}");
}

#[test]
fn hello_compatibility_rules() {
    let make = |name: &str, version: u32| Hello {
        protocol: dirigent_prime::wire::payload::ProtocolWire { name: name.into(), version },
        ..Hello::default()
    };
    assert!(make("prime-agent.daemon", 7).is_compatible());
    assert!(!make("prime-agent.daemon", 6).is_compatible());
    assert!(!make("prime-agent.daemon", 8).is_compatible());
    assert!(!make("something-else", 7).is_compatible());
}

#[test]
fn schema_revision_29_gives_a_warning_and_30_does_not() {
    let rev = |r: u32| Hello { schema_revision: Some(r), ..Hello::default() };
    assert!(rev(29).compat_warning().is_some());
    assert!(rev(30).compat_warning().is_none());
    assert!(Hello::default().compat_warning().is_none());
}

#[test]
fn error_codes_map_all_nine_and_unknown() {
    let cases = [
        ("missing_session_cwd", ErrorCode::MissingSessionCwd),
        ("session_import_file_not_found", ErrorCode::SessionImportFileNotFound),
        ("session_already_active", ErrorCode::SessionAlreadyActive),
        ("session_recovering", ErrorCode::SessionRecovering),
        ("update_restarting", ErrorCode::UpdateRestarting),
        ("command_result_uncertain", ErrorCode::CommandResultUncertain),
        ("update_prepare_refused", ErrorCode::UpdatePrepareRefused),
        ("model_provider_unauthenticated", ErrorCode::ModelProviderUnauthenticated),
        ("worker_overloaded", ErrorCode::WorkerOverloaded),
    ];
    for (wire, want) in cases {
        assert_eq!(ErrorCode::from_wire(wire), want, "{wire}");
    }
    assert_eq!(ErrorCode::from_wire("something_new"), ErrorCode::Unknown);
}

#[test]
fn limit_treats_the_sentinel_as_unlimited() {
    assert_eq!(limit(9_007_199_254_740_991), None);
    assert_eq!(limit(5000), Some(5000));
}

#[test]
fn messages_decode_string_and_block_content() {
    let string_msg = json!({"role": "assistant", "content": "scripted text", "stopReason": "stop"});
    let block_msg = json!({"role": "assistant", "content": [
        {"type": "text", "text": "faux text"},
        {"type": "toolCall", "id": "call-1", "name": "bash", "arguments": {"command": "ls"}}
    ]});
    let decoded = decode_messages(&[string_msg, block_msg]);
    let first = decoded[0].as_ref().expect("string content decodes");
    assert_eq!(first.content, ContentWire::Text("scripted text".into()));
    let second = decoded[1].as_ref().expect("block content decodes");
    let ContentWire::Blocks(blocks) = &second.content else {
        panic!("expected block content");
    };
    assert_eq!(blocks[0], BlockWire::Text("faux text".into()));
    assert!(matches!(&blocks[1], BlockWire::ToolCall { name, .. } if name == "bash"));
}

#[test]
fn one_corrupted_message_in_three_is_isolated() {
    let good = json!({"role": "user", "content": "a"});
    let bad = json!("not an object");
    let good2 = json!({"role": "user", "content": "c"});
    let results = decode_messages(&[good, bad, good2]);
    assert!(results[0].is_ok());
    assert!(matches!(results[1], Err(WireError::Malformed { .. })));
    assert!(results[2].is_ok());
}

#[test]
fn unknown_event_kind_is_kept_as_other() {
    let event = parse_event(&json!({"type": "future_event", "x": 1}));
    assert_eq!(event, EventWire::Other { kind: "future_event".into() });
}

#[test]
fn unknown_frame_kind_is_kept_as_other() {
    let parsed =
        parse_line(r#"{"type":"future_frame","payload":{}}"#).expect("unknown frame is not an error");
    assert_eq!(parsed, Inbound::Other { kind: "future_frame".into() });
}

/// A small deterministic generator (xorshift), so the robustness test needs no extra dependency.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn ten_thousand_random_and_truncated_lines_never_panic() {
    let corpus: Vec<String> = inbound_frames().into_iter().map(|(_, f)| f.to_string()).collect();
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut checked = 0;
    while checked < 10_000 {
        let base = &corpus[usize::try_from(next(&mut state)).unwrap_or(0) % corpus.len()];
        // Truncate at a char boundary, then sometimes corrupt one byte.
        let mut cut = usize::try_from(next(&mut state)).unwrap_or(0) % (base.len() + 1);
        while !base.is_char_boundary(cut) {
            cut -= 1;
        }
        let mut line = base[..cut].to_owned();
        if next(&mut state).is_multiple_of(3) && !line.is_empty() {
            line.truncate(line.len().saturating_sub(1));
            line.push('\u{7f}');
        }
        let result = parse_line(&line);
        if serde_json::from_str::<Value>(&line).is_err() {
            assert!(matches!(result, Err(WireError::NotJson(_))), "non-JSON must give NotJson: {line:?}");
        }
        checked += 1;
    }
    // Random bytes that are not JSON at all.
    for _ in 0..200 {
        let noise: String =
            (0..24).map(|_| char::from(u8::try_from(next(&mut state) % 94 + 32).unwrap_or(b' '))).collect();
        assert!(parse_line(&noise).is_err() || serde_json::from_str::<Value>(&noise).is_ok());
    }
}
