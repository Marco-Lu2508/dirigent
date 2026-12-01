//! Local tests of the fixture normaliser and of record-then-compare against the fake gateway on 127.0.0.1.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "hermes_fixture/normalise.rs"]
mod normalise;

#[path = "hermes_fixture/record.rs"]
#[allow(dead_code)]
mod record;

#[path = "support.rs"]
mod support;

use normalise::{ID, TEMP_PATH, TIMESTAMP, VERSION, diff, normalise};
use serde_json::json;

#[test]
fn replaces_ids_timestamps_temp_paths_and_versions_but_keeps_content() {
    let raw = json!({
        "session_id": "3f2b8c1e-9a4d-4e6f-8b7a-1c2d3e4f5a6b",
        "created_at": "2026-12-01T08:07:54.123Z",
        "cwd": "/tmp/hermes-contract.Ab12/cwd",
        "hermes_version": "0.23.3",
        "text": "hello world",
    });
    let n = normalise(&raw);
    assert_eq!(n["session_id"], ID);
    assert_eq!(n["created_at"], TIMESTAMP);
    assert_eq!(n["cwd"], TEMP_PATH);
    assert_eq!(n["hermes_version"], VERSION);
    assert_eq!(n["text"], "hello world", "content is never rewritten");
}

#[test]
fn replaces_numeric_timestamps_but_not_numeric_content() {
    let n = normalise(&json!({ "updated": 1_764_576_474_123_u64, "count": 7 }));
    assert_eq!(n["updated"], TIMESTAMP);
    assert_eq!(n["count"], 7, "a number that is not under a timestamp key is kept");
}

#[test]
fn sorts_keys_so_serialiser_order_does_not_matter() {
    let a = normalise(&json!({ "b": 1, "a": 2 }));
    let b = normalise(&json!({ "a": 2, "b": 1 }));
    assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
}

#[test]
fn plain_names_are_not_mistaken_for_ids() {
    let n = normalise(&json!({ "name": "contract-synthetic-job" }));
    assert_eq!(n["name"], "contract-synthetic-job");
}

#[test]
fn identical_recordings_compare_equal() {
    let rec = normalise(&json!([{ "method": "session.list", "params": { "scope": "all" } }]));
    assert!(diff(&rec, &rec).is_none());
}

#[test]
fn a_changed_value_produces_a_readable_diff() {
    let rec = normalise(&json!({ "text": "hello" }));
    let live = normalise(&json!({ "text": "goodbye" }));
    let report = diff(&rec, &live).expect("the recordings differ");
    assert!(report.contains("hello") && report.contains("goodbye"), "{report}");
}

#[test]
fn timestamps_that_differ_in_live_output_still_match_the_fixture() {
    let fixture = normalise(&json!({ "created_at": "2026-01-01T00:00:00Z" }));
    let live = normalise(&json!({ "created_at": "2026-12-01T08:07:54Z" }));
    assert!(
        diff(&fixture, &live).is_none(),
        "the timestamp is normalised away, so it cannot cause a mismatch"
    );
}

#[test]
fn opaque_id_keys_and_embedded_temp_paths_are_replaced_but_option_ids_stay() {
    let n = normalise(&json!({
        "sessionId": "20261201_083000_ab12cd",
        "optionId": "allow_once",
        "message": "wrote /home/runner/work/_temp/hermes-contract.Ab12/cwd/notes.txt (ok)",
    }));
    assert_eq!(n["sessionId"], ID);
    assert_eq!(n["optionId"], "allow_once");
    assert_eq!(n["message"], format!("wrote {TEMP_PATH} (ok)"));
}

#[test]
fn record_then_compare_round_trips_and_a_difference_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    record::record_in(dir.path(), "x", &[json!({ "b": 1, "a": "2026-01-01T00:00:00Z" })]);
    record::compare_in(dir.path(), "x", &[json!({ "a": "2030-05-05T10:00:00Z", "b": 1 })]);
    let outcome =
        std::panic::catch_unwind(|| record::compare_in(dir.path(), "x", &[json!({ "a": "t", "b": 2 })]));
    assert!(outcome.is_err(), "a changed number fails");
}
