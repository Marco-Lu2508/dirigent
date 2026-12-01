//! HM-H9 test 8, local half: the recorder and the comparer against the FAKE Hermes (gateway on 127.0.0.1 and the fake
//! agent over ACP). No real Hermes. A first run records into a temp directory, a second run with fresh ids,
//! timestamps and temp paths must compare equal, and a changed answer must fail with a readable diff.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod driver_support;

#[path = "hermes_fixture/capture.rs"]
mod capture;
#[path = "hermes_fixture/normalise.rs"]
#[allow(dead_code)]
mod normalise;
#[path = "hermes_fixture/record.rs"]
#[allow(dead_code)]
mod record;

use capture::Capture;
use dirigent_drivers::{AgentDriver, AgentRequest, SessionCommand};
use dirigent_types::{SessionEventKind, SessionState};
use driver_support::{Fixture, is_state, scenario, until};
use serde_json::{Value, json};

/// One pass over the fake: a skill list whose `updated_at` is `stamp`, then a session start and close. Returns the
/// captured steps.
async fn one_pass(stamp: &str, skill: &str) -> Vec<Value> {
    let capture = Capture::begin().await;
    let fx = Fixture::new(&[], false);
    let script = json!({
        "skills": [{"name": skill, "description": "d", "category": "ops", "enabled": true, "locked": false, "updated_at": stamp}],
    });
    std::fs::write(fx.home.path().join("admin.json"), serde_json::to_vec(&script).unwrap()).unwrap();
    fx.driver.agent_request(None, AgentRequest::Skills).await.expect("list skills");
    let mut handle = fx.start(None, &scenario("hermes-basic.json")).await.expect("start a session");
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    handle.commands.send(SessionCommand::Close).await.expect("close");
    until(&mut handle, |e| matches!(e, SessionEventKind::Closed)).await;
    capture.steps()
}

#[tokio::test]
async fn the_recording_captures_acp_frames_and_gateway_exchanges() {
    let steps = one_pass("2026-01-01T00:00:00Z", "alpha").await;
    assert!(
        steps.iter().any(|s| s["channel"] == "acp"
            && s["direction"] == "outgoing"
            && s["frame"]["method"] == "initialize"),
        "the initialize request crossed the ACP tap: {steps:?}"
    );
    assert!(
        steps.iter().any(|s| s["channel"] == "acp" && s["direction"] == "incoming"),
        "an agent frame was tapped"
    );
    assert!(steps.iter().any(|s| s["channel"] == "http"), "the native HTTP skill list was tapped: {steps:?}");
}

#[tokio::test]
async fn a_second_run_with_new_ids_timestamps_and_paths_matches_the_recording() {
    let dir = tempfile::tempdir().unwrap();
    let first = one_pass("2026-01-01T00:00:00Z", "alpha").await;
    record::record_in(dir.path(), "local", &first);
    let second = one_pass("2026-12-01T08:30:15Z", "alpha").await;
    record::compare_in(dir.path(), "local", &second);
}

#[tokio::test]
async fn a_changed_gateway_answer_fails_the_comparison_with_a_readable_diff() {
    let dir = tempfile::tempdir().unwrap();
    let first = one_pass("2026-01-01T00:00:00Z", "alpha").await;
    record::record_in(dir.path(), "local", &first);
    let changed = one_pass("2026-01-01T00:00:00Z", "beta").await;
    let outcome = std::panic::catch_unwind(|| record::compare_in(dir.path(), "local", &changed));
    let payload = outcome.expect_err("a different skill name must fail the comparison");
    let message = payload.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(message.contains("alpha") && message.contains("beta"), "the diff names both values: {message}");
}

#[test]
fn a_missing_fixture_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let outcome = std::panic::catch_unwind(|| record::compare_in(dir.path(), "never-recorded", &[json!({})]));
    assert!(outcome.is_err(), "comparing without a recording must not pass");
}
