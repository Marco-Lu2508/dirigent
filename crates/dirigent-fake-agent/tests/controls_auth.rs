//! Acceptance tests for CAT-1: auth methods, `--login`, session controls, legacy models and auth expiry.

// Test code: `expect` is acceptable, and JSON values are passed by value for call-site brevity.
#![allow(clippy::expect_used, clippy::needless_pass_by_value)]
mod support;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use support::{FakeAgent, call, call_raw, message_text, prompt, scenario_path, update_kind};

const NEW: &str = "session/new";
const NEW_PARAMS: fn() -> Value = || json!({"cwd": "/tmp", "mcpServers": []});

fn initialize(agent: &mut FakeAgent, caps: Value) -> Value {
    call(agent, "initialize", json!({"protocolVersion": 1, "clientCapabilities": caps})).0
}

fn new_session(agent: &mut FakeAgent) -> Value {
    call(agent, NEW, NEW_PARAMS()).0
}

fn session_id(result: &Value) -> String {
    result["sessionId"].as_str().expect("sessionId").to_owned()
}

fn method_ids(init: &Value) -> Vec<&str> {
    init["authMethods"].as_array().expect("authMethods").iter().filter_map(|m| m["id"].as_str()).collect()
}

fn ids_of<'a>(list: &'a Value, key: &str) -> Vec<&'a str> {
    list.as_array().expect("array").iter().filter_map(|o| o[key].as_str()).collect()
}

/// Writes a copy of scenario `name` with `auth.state_file` set to `<dir>/state` and returns its path.
fn scenario_with_state(name: &str, dir: &Path) -> PathBuf {
    let text = std::fs::read_to_string(scenario_path(name)).expect("read scenario");
    let mut value: Value = serde_json::from_str(&text).expect("scenario json");
    value["auth"]["state_file"] = json!(dir.join("state"));
    let path = dir.join(name);
    std::fs::write(&path, value.to_string()).expect("write scenario");
    path
}

/// Runs `fake-agent --login --script <script>` with `input` on stdin and returns (exit code, stdout).
fn run_login(script: &Path, input: &str) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dirigent-fake-agent"))
        .arg("--login")
        .arg("--script")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start login");
    child.stdin.take().expect("stdin").write_all(input.as_bytes()).expect("write code");
    let out = child.wait_with_output().expect("wait for login");
    (out.status.code(), String::from_utf8(out.stdout).expect("utf8"))
}

/// Test 1: `initialize` lists both methods; the terminal one only when the client advertised `auth.terminal`.
#[test]
fn cat1_1_initialize_lists_methods_terminal_only_when_advertised() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_auth.json")));
    let init = initialize(&mut agent, json!({"auth": {"terminal": true}}));
    assert_eq!(method_ids(&init), ["api-key", "browser"]);
    assert_eq!(init["authMethods"][1]["type"], json!("terminal"));
    assert_eq!(init["authMethods"][1]["args"], json!(["--login"]));
    assert_eq!(init["agentCapabilities"]["auth"]["logout"], json!({}));
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_auth.json")));
    assert_eq!(method_ids(&initialize(&mut agent, json!({}))), ["api-key"]);
}

/// Test 2: `required`: `session/new` fails with -32000 until `authenticate` succeeds; unknown ids are rejected.
#[test]
fn cat1_2_required_auth_blocks_session_new_until_authenticated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut agent = FakeAgent::spawn(Some(&scenario_with_state("p1_auth.json", dir.path())));
    initialize(&mut agent, json!({}));
    assert_eq!(call_raw(&mut agent, NEW, NEW_PARAMS())["error"]["code"], json!(-32000));
    let unknown = call_raw(&mut agent, "authenticate", json!({"methodId": "nope"}));
    assert_eq!(unknown["error"]["code"], json!(-32602));
    let terminal = call_raw(&mut agent, "authenticate", json!({"methodId": "browser"}));
    assert_eq!(terminal["error"]["code"], json!(-32602), "terminal methods are not run by the agent");
    assert!(!dir.path().join("state").exists());
    call(&mut agent, "authenticate", json!({"methodId": "api-key"}));
    assert!(dir.path().join("state").exists(), "authenticate writes the state file");
    let sid = session_id(&new_session(&mut agent));
    assert_eq!(message_text(&prompt(&mut agent, &sid, "hi").1), "authorised");
}

/// Test 3: `--login` prints the URL; `ABC123` exits 0 and writes the state file, anything else exits 1.
#[test]
fn cat1_3_login_mode_checks_the_code_and_writes_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = scenario_with_state("p1_auth.json", dir.path());
    let (code, out) = run_login(&script, "WRONG\n");
    assert_eq!(code, Some(1));
    assert!(out.contains("Open https://example.test/login?code=ABC123"), "stdout: {out}");
    assert!(!dir.path().join("state").exists());
    assert_eq!(run_login(&script, "ABC123\n").0, Some(0));
    assert!(dir.path().join("state").exists());
    // The state file written by the login counts as authenticated for the agent.
    let mut agent = FakeAgent::spawn(Some(&script));
    initialize(&mut agent, json!({}));
    new_session(&mut agent);
}

/// Test 4: `session/new` returns modes and options in declared order, with groups.
#[test]
fn cat1_4_session_new_returns_modes_and_grouped_options_in_order() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_controls.json")));
    initialize(&mut agent, json!({}));
    let result = new_session(&mut agent);
    assert_eq!(result["modes"]["currentModeId"], json!("ask"));
    assert_eq!(ids_of(&result["modes"]["availableModes"], "id"), ["ask", "code"]);
    let options = &result["configOptions"];
    assert_eq!(ids_of(options, "id"), ["model", "effort", "stream"]);
    assert_eq!(options[0]["category"], json!("model"));
    assert_eq!(options[0]["currentValue"], json!("deep-0"));
    assert_eq!(ids_of(&options[0]["options"], "group"), ["fast", "slow"]);
    assert_eq!(options[0]["options"][1]["options"][0]["value"], json!("deep-1"));
    assert_eq!(options[1]["options"][0]["value"], json!("low"));
    assert_eq!(options[2]["type"], json!("boolean"));
    assert_eq!(options[2]["currentValue"], json!(true));
}

/// Test 5: `set_config_option` and `set_mode` change the state; the reply echoes it; the response lists all options.
#[test]
fn cat1_5_set_config_option_and_mode_change_state() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_controls.json")));
    initialize(&mut agent, json!({}));
    let sid = session_id(&new_session(&mut agent));
    let first = message_text(&prompt(&mut agent, &sid, "hi").1);
    assert!(first.ends_with("[model=deep-0 mode=ask effort=low]"), "{first}");
    let params = json!({"sessionId": sid, "configId": "model", "value": "deep-1"});
    let (set, _) = call(&mut agent, "session/set_config_option", params);
    assert_eq!(ids_of(&set["configOptions"], "id"), ["model", "effort", "stream"]);
    assert_eq!(set["configOptions"][0]["currentValue"], json!("deep-1"));
    call(&mut agent, "session/set_mode", json!({"sessionId": sid, "modeId": "code"}));
    let second = message_text(&prompt(&mut agent, &sid, "again").1);
    assert!(second.ends_with("[model=deep-1 mode=code effort=low]"), "{second}");
}

/// Test 6: legacy: the raw `session/new` result has `models`; untyped `session/set_model` changes it; a typed
/// client ignores the field.
#[test]
fn cat1_6_legacy_models_and_set_model() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_legacy.json")));
    initialize(&mut agent, json!({}));
    let result = new_session(&mut agent);
    assert_eq!(result["models"]["currentModelId"], json!("m1"));
    assert_eq!(result["models"]["availableModels"][1], json!({"modelId": "m2", "name": "Model 2"}));
    let typed: agent_client_protocol::v1::schema::NewSessionResponse =
        serde_json::from_value(result.clone()).expect("a typed parse ignores `models`");
    assert_eq!(typed.session_id.to_string(), session_id(&result));
    let sid = session_id(&result);
    let bad = call_raw(&mut agent, "session/set_model", json!({"sessionId": sid, "modelId": "zz"}));
    assert_eq!(bad["error"]["code"], json!(-32602));
    call(&mut agent, "session/set_model", json!({"sessionId": sid, "modelId": "m2"}));
    let reply = message_text(&prompt(&mut agent, &sid, "hi").1);
    assert!(reply.contains("[model=m2 mode=ask"), "{reply}");
    // Without `legacy_models` there is no `models` field and no `session/set_model`.
    let mut plain = FakeAgent::spawn(Some(&scenario_path("p1_auth.json")));
    initialize(&mut plain, json!({}));
    let denied = call_raw(&mut plain, "session/set_model", json!({"sessionId": "x", "modelId": "m"}));
    assert_eq!(denied["error"]["code"], json!(-32601));
}

/// Test 7: `resend_every_turn` sends exactly one `config_option_update` per turn.
#[test]
fn cat1_7_resend_every_turn_sends_one_update_per_turn() {
    let mut agent = FakeAgent::spawn(Some(&scenario_path("p1_controls.json")));
    initialize(&mut agent, json!({}));
    let sid = session_id(&new_session(&mut agent));
    for _ in 0..2 {
        let (_, updates) = prompt(&mut agent, &sid, "hi");
        assert_eq!(updates.iter().filter(|m| update_kind(m) == Some("config_option_update")).count(), 1);
    }
}

/// Extra: `expire_after_turns` makes the agent demand authentication again after that many turns.
#[test]
fn cat1_expire_after_turns_requires_authentication_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut agent = FakeAgent::spawn(Some(&scenario_with_state("p1_expire.json", dir.path())));
    initialize(&mut agent, json!({}));
    call(&mut agent, "authenticate", json!({"methodId": "api-key"}));
    let sid = session_id(&new_session(&mut agent));
    prompt(&mut agent, &sid, "one");
    let params = json!({"sessionId": sid, "prompt": [{"type": "text", "text": "two"}]});
    assert_eq!(call_raw(&mut agent, "session/prompt", params)["error"]["code"], json!(-32000));
    assert_eq!(call_raw(&mut agent, NEW, NEW_PARAMS())["error"]["code"], json!(-32000));
    assert!(!dir.path().join("state").exists(), "expiry removes the state file");
    call(&mut agent, "authenticate", json!({"methodId": "api-key"}));
    prompt(&mut agent, &sid, "three");
}
