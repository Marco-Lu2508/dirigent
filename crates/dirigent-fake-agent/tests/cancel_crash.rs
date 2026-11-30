//! Acceptance tests a5 and a7: cancellation during a sleep and crash exit codes.

mod support;

use std::time::{Duration, Instant};

use serde_json::json;
use support::{FakeAgent, is_response_to, scenario_path, start_session};

/// a5: `session/cancel` during `sleep_ms: 5000` makes the prompt respond `cancelled` within one second.
#[test]
fn a5_cancel_during_sleep_returns_cancelled_quickly() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("cancel.json")));
    let session = start_session(&mut agent);

    let prompt_id = agent.send_request(
        "session/prompt",
        json!({"sessionId": session, "prompt": [{"type": "text", "text": "slow"}]}),
    );
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    agent.send_notification("session/cancel", json!({"sessionId": session}));

    let response = loop {
        let msg = agent.next_message();
        if is_response_to(&msg, prompt_id) {
            break msg;
        }
    };
    let elapsed = started.elapsed();
    assert_eq!(response["result"]["stopReason"], json!("cancelled"));
    assert!(elapsed < Duration::from_secs(1), "cancel took {elapsed:?}");
}

/// a7: `crash: 3` makes the process exit with code 3.
#[test]
fn a7_crash_step_exits_with_code() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("crash.json")));
    let session = start_session(&mut agent);
    agent.send_request(
        "session/prompt",
        json!({"sessionId": session, "prompt": [{"type": "text", "text": "boom"}]}),
    );
    assert_eq!(agent.wait_exit(), Some(3));
}
