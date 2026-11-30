//! Acceptance tests a3, a4 and a6: scripted update order, permissions and file reads.

mod support;

use serde_json::json;
use support::{
    FakeAgent, message_text, method, prompt, prompt_with, scenario_path, start_session, update_kinds,
};

/// a3: thought, tool call, tool update and plan are streamed in scenario order.
#[test]
fn a3_scenario_update_kinds_in_order() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("streaming.json")));
    let session = start_session(&mut agent);
    let (result, updates) = prompt(&mut agent, &session, "stream please");
    assert_eq!(result["stopReason"], json!("end_turn"));
    assert_eq!(
        update_kinds(&updates),
        vec!["agent_thought_chunk", "tool_call", "tool_call_update", "plan", "agent_message_chunk",]
    );
}

/// a4: `allow` continues to `end_turn`; `reject` with `on_reject: end_turn` ends the turn early.
#[test]
fn a4_permission_allow_continues_and_reject_ends_turn() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("permission.json")));
    let session = start_session(&mut agent);

    let (result, updates) = prompt_with(&mut agent, &session, "permit", |agent, req| {
        assert_eq!(method(req), Some("session/request_permission"));
        let answer = json!({"outcome": {"outcome": "selected", "optionId": "allow"}});
        agent.respond(&req["id"], answer);
    });
    assert_eq!(result["stopReason"], json!("end_turn"));
    assert_eq!(message_text(&updates), "continued");

    let (result, updates) = prompt_with(&mut agent, &session, "permit", |agent, req| {
        let answer = json!({"outcome": {"outcome": "selected", "optionId": "reject"}});
        agent.respond(&req["id"], answer);
    });
    assert_eq!(result["stopReason"], json!("end_turn"));
    assert_eq!(message_text(&updates), "", "steps after a rejected permission must not run");
}

/// a6: `read_file` sends `fs/read_text_file` to the client and streams the returned content as a message.
#[test]
fn a6_read_file_asks_client_and_streams_content() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("read_file.json")));
    let session = start_session(&mut agent);

    let mut asked = false;
    let (result, updates) = prompt_with(&mut agent, &session, "read it", |agent, req| {
        assert_eq!(method(req), Some("fs/read_text_file"));
        assert_eq!(req["params"]["path"], json!("/fake/notes.txt"));
        asked = true;
        agent.respond(&req["id"], json!({"content": "file says hi"}));
    });
    assert!(asked, "the agent must request the file from the client");
    assert_eq!(result["stopReason"], json!("end_turn"));
    assert_eq!(message_text(&updates), "file says hi");
}
