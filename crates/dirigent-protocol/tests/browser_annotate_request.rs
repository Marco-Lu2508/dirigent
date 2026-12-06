//! The annotate request body (P4 PB9b): it round-trips through `serde_json`, carries the agent `session_id`, and its wire
//! form matches a committed golden file byte for byte.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_protocol::api::AnnotateRequest;
use dirigent_types::SessionId;

const GOLDEN: &str = include_str!("golden_browser/annotate_request.json");

fn sample() -> AnnotateRequest {
    AnnotateRequest {
        x: 10.0,
        y: 20.0,
        w: 100.0,
        h: 40.0,
        note: "make it bigger".to_owned(),
        session_id: SessionId::new("agent-1"),
    }
}

#[test]
fn annotate_request_round_trips() {
    let text = serde_json::to_string(&sample()).expect("serialise");
    let back: AnnotateRequest = serde_json::from_str(&text).expect("decode");
    assert_eq!(back, sample());
}

#[test]
fn annotate_request_matches_golden_bytes() {
    let value: AnnotateRequest = serde_json::from_str(GOLDEN).expect("golden decodes");
    let mut expected = serde_json::to_string_pretty(&value).expect("serialise");
    expected.push('\n');
    assert_eq!(GOLDEN, expected, "annotate_request.json does not re-serialise byte for byte");
}

#[test]
fn annotate_request_without_session_id_is_refused() {
    let body = r#"{"x":1.0,"y":1.0,"w":1.0,"h":1.0,"note":"n"}"#;
    assert!(serde_json::from_str::<AnnotateRequest>(body).is_err(), "session_id is required");
}
