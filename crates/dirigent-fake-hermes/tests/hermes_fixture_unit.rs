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
fn hermes_session_ids_become_placeholders_wherever_they_sit() {
    let id = format!("local-{}", "ab12".repeat(16));
    let n = normalise(&json!({ "acpSessionId": id, "text": format!("resumed {id}.") }));
    assert_eq!(n["acpSessionId"], ID);
    assert_eq!(n["text"], format!("resumed {ID}."));
    let short = normalise(&json!({ "text": "local-abc is not a session id" }));
    assert_eq!(short["text"], "local-abc is not a session id");
}

#[test]
fn title_counters_cron_job_paths_and_heartbeat_ages_do_not_matter() {
    let n = normalise(&json!({
        "title": "Fake session title #12",
        "path": "/api/cron/jobs/79367aff5ef4/pause",
        "scheduler_heartbeat_age_s": 18.7,
        "other": "Fake #12",
    }));
    assert_eq!(n["title"], "Fake session title");
    assert_eq!(n["path"], format!("/api/cron/jobs/{ID}/pause"));
    assert_eq!(n["scheduler_heartbeat_age_s"], TIMESTAMP);
    assert_eq!(n["other"], "Fake #12", "only titles lose their counter");
    assert_eq!(normalise(&json!({ "title": "A #b" }))["title"], "A #b");
    let edit = normalise(&json!({ "title": "Approve edit: /mnt/x/hermes-contract.AbC/cwd/notes.txt" }));
    assert_eq!(edit["title"], format!("Approve edit: {TEMP_PATH}"));
}

#[test]
fn racing_meta_updates_are_put_in_a_fixed_order() {
    let update = |direction: &str, kind: &str| {
        json!({ "channel": "acp", "direction": direction,
                "frame": { "params": { "update": { "sessionUpdate": kind } } } })
    };
    let a = [
        update("incoming", "usage_update"),
        update("incoming", "session_info_update"),
        update("outgoing", "x"),
    ];
    let b = [
        update("incoming", "session_info_update"),
        update("incoming", "usage_update"),
        update("outgoing", "x"),
    ];
    assert_eq!(record::canonical_order(&a), record::canonical_order(&b));
    // Other frames keep their place: a turn's own updates are never reordered.
    let c = [update("incoming", "agent_message_chunk"), update("incoming", "usage_update")];
    assert_eq!(record::canonical_order(&c), c.to_vec());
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

fn poll(response: &serde_json::Value) -> serde_json::Value {
    json!({ "channel": "rpc", "method": "subagent.list", "request": { "session_id": "s1" }, "response": response })
}

#[test]
fn the_number_of_idle_polls_does_not_matter_not_even_zero_against_one() {
    let other = json!({ "channel": "rpc", "method": "session.list", "request": {}, "response": { "n": 1 } });
    let empty = || poll(&json!({ "delegations": [], "subagents": [] }));
    let none = [other.clone()];
    let one = [other.clone(), empty()];
    let three = [other.clone(), empty(), empty(), empty()];
    let dir = tempfile::tempdir().unwrap();
    record::record_in(dir.path(), "polls", &one);
    record::compare_in(dir.path(), "polls", &none);
    record::compare_in(dir.path(), "polls", &three);
    assert_eq!(record::collapse_polls(&three).len(), 1, "idle polls are dropped");
    let apart = [empty(), other.clone(), empty()];
    assert_eq!(record::collapse_polls(&apart).len(), 1, "idle polls drop even when other steps sit between");
    assert_eq!(record::collapse_polls(&[other.clone(), other.clone()]).len(), 2, "only polls collapse");
}

#[test]
fn identical_polls_that_report_something_collapse_to_one() {
    let busy = || poll(&json!({ "delegations": [], "subagents": [{ "subagent_id": "a" }] }));
    assert_eq!(record::collapse_polls(&[busy(), busy(), busy()]).len(), 1);
}

#[test]
fn a_poll_with_another_response_is_still_a_difference() {
    let empty = poll(&json!({ "delegations": [], "subagents": [] }));
    let busy = poll(&json!({ "delegations": [], "subagents": [{ "subagent_id": "a" }] }));
    let dir = tempfile::tempdir().unwrap();
    record::record_in(dir.path(), "polls2", std::slice::from_ref(&empty));
    let outcome =
        std::panic::catch_unwind(|| record::compare_in(dir.path(), "polls2", &[empty.clone(), busy.clone()]));
    assert!(outcome.is_err(), "a poll that answers differently is a new step");
    assert_eq!(
        record::collapse_polls(&[empty.clone(), busy.clone(), empty]).len(),
        1,
        "the idle polls go, the busy one stays"
    );
}
