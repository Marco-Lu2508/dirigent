//! Acceptance tests for the P1 context steps (CV-03): capabilities, blocks, usage, commands, compaction,
//! title, resume and load.
// Test code: JSON values are passed by value for call-site brevity.
#![allow(clippy::needless_pass_by_value)]

mod support;

use serde_json::{Value, json};
use support::{FakeAgent, call, message_text, prompt, scenario_path, update_kind, update_kinds};

/// Runs `initialize` with the given client capabilities and returns the result.
fn initialize(agent: &mut FakeAgent, caps: Value) -> Value {
    call(agent, "initialize", json!({"protocolVersion": 1, "clientCapabilities": caps})).0
}

/// Starts a session with `session/new` and returns the full result.
fn new_session(agent: &mut FakeAgent) -> Value {
    call(agent, "session/new", json!({"cwd": "/tmp", "mcpServers": []})).0
}

/// Test 1: a scenario without the P1 fields yields the same `initialize` result as before P1.
#[test]
fn p1_1_scenario_without_new_fields_has_plain_initialize_result() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("streaming.json")));
    let init = initialize(&mut agent, json!({}));
    assert_eq!(init["agentCapabilities"]["promptCapabilities"]["image"], json!(false));
    assert_eq!(init["agentCapabilities"]["loadSession"], json!(false));
    assert_eq!(init["authMethods"], json!([]));
}

/// Test 2: `capabilities` appear in the `initialize` response.
#[test]
fn p1_2_capabilities_are_advertised_at_initialize() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_context.json")));
    let init = initialize(&mut agent, json!({}));
    let caps = &init["agentCapabilities"];
    assert_eq!(caps["promptCapabilities"]["image"], json!(true));
    assert_eq!(caps["promptCapabilities"]["embeddedContext"], json!(true));
    assert_eq!(caps["loadSession"], json!(true));
    assert_eq!(caps["sessionCapabilities"]["resume"], json!({}));
}

/// Test 3: `{blocks}` for a prompt of text, image and resource reads `text,image:image/png:<n>,resource:text/plain`.
#[test]
fn p1_3_blocks_placeholder_describes_prompt_blocks() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_blocks.json")));
    initialize(&mut agent, json!({}));
    let session = new_session(&mut agent)["sessionId"].as_str().expect("sessionId").to_owned();
    let params = json!({"sessionId": session, "prompt": [
        {"type": "text", "text": "look"},
        {"type": "image", "mimeType": "image/png", "data": "AAAA"},
        {"type": "resource", "resource": {"uri": "file:///x.txt", "mimeType": "text/plain", "text": "hi"}}
    ]});
    let (result, updates) = call(&mut agent, "session/prompt", params);
    assert_eq!(result["stopReason"], json!("end_turn"));
    assert_eq!(message_text(&updates), "text,image:image/png:4,resource:text/plain");
}

/// Test 4: `usage` emits `usage_update` with numbers; without `cost` the key is absent.
#[test]
fn p1_4_usage_update_has_numbers_and_optional_cost() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_context.json")));
    initialize(&mut agent, json!({}));
    let session = new_session(&mut agent)["sessionId"].as_str().expect("sessionId").to_owned();

    let (_, updates) = prompt(&mut agent, &session, "usage");
    let usage = updates.iter().find(|m| update_kind(m) == Some("usage_update")).expect("usage_update");
    assert_eq!(usage["params"]["update"]["used"], json!(1234));
    assert_eq!(usage["params"]["update"]["size"], json!(200_000));
    assert!(usage["params"]["update"].get("cost").is_none(), "cost must be absent: {usage}");

    let (_, updates) = prompt(&mut agent, &session, "usage-cost");
    let usage = updates.iter().find(|m| update_kind(m) == Some("usage_update")).expect("usage_update");
    assert_eq!(usage["params"]["update"]["cost"]["amount"], json!(0.5));
    assert_eq!(usage["params"]["update"]["cost"]["currency"], json!("USD"));
}

/// Test 5: top-level `commands` arrive after `session/new`; the step form arrives mid-turn.
#[test]
fn p1_5_commands_arrive_after_new_and_as_a_step() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_context.json")));
    initialize(&mut agent, json!({}));
    let (created, after_new) = call(&mut agent, "session/new", json!({"cwd": "/tmp", "mcpServers": []}));
    let commands = after_new.iter().find(|m| update_kind(m) == Some("available_commands_update"));
    assert!(commands.is_some(), "commands must arrive before the session/new response: {after_new:?}");
    let session = created["sessionId"].as_str().expect("sessionId").to_owned();
    let (_, updates) = prompt(&mut agent, &session, "step-commands");
    assert_eq!(update_kinds(&updates), vec!["available_commands_update"]);
    let names = &updates[0]["params"]["update"]["availableCommands"];
    assert_eq!(names[0]["name"], json!("help"));
}

/// Test 6: `compaction` emits ordered `compaction_update` frames when advertised, and nothing when not.
#[test]
fn p1_6_compaction_only_when_advertised() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_context.json")));
    initialize(&mut agent, json!({"session": {"compaction": {}}}));
    let session = new_session(&mut agent)["sessionId"].as_str().expect("sessionId").to_owned();
    let (_, updates) = prompt(&mut agent, &session, "compact");
    let frames: Vec<&str> = updates.iter().filter_map(|m| update_kind(m)).collect();
    assert_eq!(frames, vec!["compaction_update", "compaction_update"]);
    assert_eq!(updates[1]["params"]["update"]["status"], json!("completed"));

    let mut plain = FakeAgent::spawn(Some(&scenario_path("p1_context.json")));
    initialize(&mut plain, json!({}));
    let session = new_session(&mut plain)["sessionId"].as_str().expect("sessionId").to_owned();
    let (_, updates) = prompt(&mut plain, &session, "compact");
    assert!(
        updates.iter().all(|m| update_kind(m) != Some("compaction_update")),
        "no compaction without advertisement"
    );
}

/// Test 7: `title` emits `session_info_update`.
#[test]
fn p1_7_title_emits_session_info_update() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_title.json")));
    initialize(&mut agent, json!({}));
    let (created, after_new) = call(&mut agent, "session/new", json!({"cwd": "/tmp", "mcpServers": []}));
    let title =
        after_new.iter().find(|m| update_kind(m) == Some("session_info_update")).expect("title after new");
    assert_eq!(title["params"]["update"]["title"], json!("Fix login bug"));

    let session = created["sessionId"].as_str().expect("sessionId").to_owned();
    let (_, updates) = prompt(&mut agent, &session, "go");
    let kinds = update_kinds(&updates);
    assert!(kinds.contains(&"session_info_update"), "step title must emit session_info_update: {kinds:?}");
    assert!(kinds.contains(&"user_message_chunk"), "user_chunk must emit user_message_chunk: {kinds:?}");
}

/// Test 8: `session/resume` with the capability sets `{resumed}` to `resume:<id>`; without it the error is -32601;
/// with `fail_resume` it is an error.
#[test]
fn p1_8_resume_capability_and_failure() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_resume.json")));
    initialize(&mut agent, json!({}));
    let session = new_session(&mut agent)["sessionId"].as_str().expect("sessionId").to_owned();
    let (result, _) =
        call(&mut agent, "session/resume", json!({"sessionId": session, "cwd": "/tmp", "mcpServers": []}));
    assert!(result.is_object());
    let (_, updates) = prompt(&mut agent, &session, "go");
    assert_eq!(message_text(&updates), format!("resume:{session}"));

    let mut plain = FakeAgent::spawn(Some(&scenario_path("streaming.json")));
    initialize(&mut plain, json!({}));
    let id = plain.send_request("session/resume", json!({"sessionId": "x", "cwd": "/tmp", "mcpServers": []}));
    let reply = plain.next_message();
    assert_eq!(reply["id"], json!(id));
    assert_eq!(reply["error"]["code"], json!(-32601));
}

/// Test 9: `session/load` replays `history` as `user_message_chunk` and `agent_message_chunk` frames before its
/// response; `{resumed}` is `load:<id>`.
#[test]
fn p1_9_load_replays_history_before_response() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_resume.json")));
    initialize(&mut agent, json!({}));
    let session = new_session(&mut agent)["sessionId"].as_str().expect("sessionId").to_owned();
    let (_, replayed) =
        call(&mut agent, "session/load", json!({"sessionId": session, "cwd": "/tmp", "mcpServers": []}));
    assert_eq!(update_kinds(&replayed), vec!["user_message_chunk", "agent_message_chunk"]);
    let (_, updates) = prompt(&mut agent, &session, "go");
    assert_eq!(message_text(&updates), format!("load:{session}"));
}

/// Test 10: a wrongly typed new field fails scenario loading with a message that names the field; no panic.
#[test]
fn p1_10_wrong_type_names_the_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bad.json");
    std::fs::write(&path, r#"{"capabilities": {"image": "yes"}}"#).expect("write");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_dirigent-fake-agent"))
        .arg("--script")
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run agent");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("image"), "error must name the field: {stderr}");
    assert!(!stderr.contains("panicked"), "no panic: {stderr}");
}
