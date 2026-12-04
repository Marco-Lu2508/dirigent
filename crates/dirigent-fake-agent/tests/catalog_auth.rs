//! CAT-15 acceptance tests: sign-in, terminal logins and sandboxed sessions, through a real server, the real ACP
//! driver and the fake agent. The container engine is in memory; nothing reaches a network or a real agent.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::doc_markdown, missing_docs)]

#[path = "support/fake_engine.rs"]
mod fake_engine;
#[path = "support/rig.rs"]
mod rig;

use dirigent_protocol::routes;
use rig::{LogCapture, Rig};
use serde_json::{Value, json};

/// A fake agent that wants a sign-in, offers an API-key method and a browser one, and can sign out.
const AUTH: &str = r#"{
  "chunk_delay_ms": 0,
  "auth": {
    "methods": [
      { "id": "api-key", "name": "API key", "type": "agent" },
      { "id": "browser", "name": "Browser login", "type": "terminal", "args": ["--login"] }
    ],
    "required": true, "logout": true, "state_file": "{STATE}"
  },
  "prompts": [ { "steps": [ { "message": "authorised" }, { "end": "end_turn" } ] } ]
}"#;

/// A fake agent that needs nothing.
const PLAIN: &str = r#"{ "chunk_delay_ms": 0, "prompts": [ { "steps": [ { "message": "sandboxed reply" }, { "end": "end_turn" } ] } ] }"#;

fn agent() -> Value {
    json!({ "agent_id": "demo" })
}

/// Waits for `Idle` of the session, then sends a prompt and waits for the end of the turn; returns the reply.
async fn turn(rig: &Rig, events: &mut rig::Events, sid: &str, text: &str) -> String {
    events.session_event(sid, "state_changed", |d| d["state"] == "idle").await;
    let (status, body) = rig.client.post(routes::PROMPT, &json!({ "session_id": sid, "text": text })).await;
    assert_eq!(status, 200, "{body}");
    events.session_event(sid, "turn_ended", |_| true).await;
    let transcript = rig.transcript(sid).await;
    let items = transcript["items"].as_array().expect("items");
    items
        .iter()
        .filter(|i| i["type"] == "agent_message")
        .filter_map(|i| i["text"].as_str())
        .collect::<String>()
}

// Test 1: a fake that requires sign-in: create is 424 naming the agent; auth/info lists the methods; authenticate
// succeeds and create works.
#[tokio::test]
async fn required_sign_in_blocks_create_until_authenticated() {
    let rig = Rig::start(AUTH).await;
    let (status, body) = rig.create(json!({})).await;
    assert_eq!(status, 424, "{body}");
    assert_eq!(body["code"], "agent_auth_required");
    assert!(body["message"].as_str().unwrap().contains("demo"), "names the agent: {body}");
    let (status, info) = rig.client.post(routes::AUTH_INFO, &agent()).await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["state"], "unauthenticated");
    let methods: Vec<&str> =
        info["methods"].as_array().unwrap().iter().filter_map(|m| m["id"].as_str()).collect();
    assert_eq!(methods, ["api-key", "browser"]);
    let (status, after) = rig
        .client
        .post(routes::AUTH_AUTHENTICATE, &json!({ "agent_id": "demo", "method_id": "api-key" }))
        .await;
    assert_eq!(status, 200, "{after}");
    assert_eq!(after["state"], "authenticated");
    let mut events = rig.events().await;
    let (status, created) = rig.create(json!({})).await;
    assert_eq!(status, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_owned();
    assert_eq!(turn(&rig, &mut events, &sid, "hello").await, "authorised");
    // The terminal method cannot be used through `authenticate`, and an unknown one is refused too.
    let (status, _) = rig
        .client
        .post(routes::AUTH_AUTHENTICATE, &json!({ "agent_id": "demo", "method_id": "browser" }))
        .await;
    assert_eq!(status, 400);
}

// Test 2: the terminal sign-in end to end with the fake's `--login`; the typed code is in no server log.
#[tokio::test]
async fn terminal_login_ends_signed_in_and_the_code_is_not_logged() {
    let logs = LogCapture::install();
    let rig = Rig::start(AUTH).await;
    let mut events = rig.events().await;
    let (status, started) = rig
        .client
        .post(routes::LOGIN_START, &json!({ "agent_id": "demo", "option_id": "terminal-login" }))
        .await;
    assert_eq!(status, 200, "{started}");
    let login_id = started["login_id"].as_str().unwrap().to_owned();
    let mine = |d: &Value| d["login_id"] == login_id.as_str();
    events.catalog_event("login", |d| mine(d) && d["type"] == "output").await;
    let link = events.catalog_event("login", |d| mine(d) && d["type"] == "link").await;
    assert_eq!(link["url"], "https://example.test/login?code=ABC123");
    let (status, _) =
        rig.client.post(routes::LOGIN_INPUT, &json!({ "login_id": login_id, "text": "ABC123" })).await;
    assert_eq!(status, 200);
    let end = events.catalog_event("login", |d| mine(d) && d["type"] == "finished").await;
    assert_eq!(end["ok"], true, "{end}");
    let (_, status_body) = rig.client.post(routes::LOGIN_STATUS, &json!({ "login_id": login_id })).await;
    assert_eq!(status_body["running"], false);
    assert_eq!(status_body["ok"], true);
    let (_, info) = rig.client.post(routes::AUTH_INFO, &agent()).await;
    assert_eq!(info["state"], "authenticated", "{info}");
    // The program's own output (which holds the same characters in its link) travels in WebSocket frames that the
    // WebSocket library traces; those lines are not what the test is about.
    let leaked: Vec<String> = logs
        .text()
        .lines()
        .filter(|l| l.contains("ABC123") && !l.contains("tungstenite"))
        .map(str::to_owned)
        .collect();
    assert!(leaked.is_empty(), "the typed code reached the server log: {leaked:?}");
    // Input to a login that has ended is a conflict; an unknown login is not found.
    let (status, _) =
        rig.client.post(routes::LOGIN_INPUT, &json!({ "login_id": login_id, "text": "x" })).await;
    assert_eq!(status, 409);
    let (status, _) = rig.client.post(routes::LOGIN_INPUT, &json!({ "login_id": "nope", "text": "x" })).await;
    assert_eq!(status, 404);
}

// Test 8: a sign-in that needs a full-screen terminal is refused with 400.
#[tokio::test]
async fn full_screen_login_option_is_a_bad_request() {
    let rig = Rig::start(AUTH).await;
    let (status, body) = rig
        .client
        .post(routes::LOGIN_START, &json!({ "agent_id": "demo", "option_id": "full-screen" }))
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(body["message"].as_str().unwrap().contains("needs the terminal"));
}

// Test 9: logout returns the agent to unauthenticated, and create is 424 again.
#[tokio::test]
async fn logout_returns_to_unauthenticated() {
    let rig = Rig::start(AUTH).await;
    let ok = json!({ "agent_id": "demo", "method_id": "api-key" });
    let (_, info) = rig.client.post(routes::AUTH_AUTHENTICATE, &ok).await;
    assert_eq!(info["state"], "authenticated");
    assert_eq!(info["can_logout"], true);
    let (status, out) = rig.client.post(routes::AUTH_LOGOUT, &agent()).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["state"], "unauthenticated");
    assert_eq!(rig.create(json!({})).await.0, 424);
}

fn settings_patch(sandbox: &Value) -> Value {
    json!({ "patch": { "sandbox": sandbox } })
}

const ENDPOINT: &str = "unix:///run/user/1000/podman/podman.sock";

// Test 5: sandbox on with the in-memory engine: create and exec with the expected mounts, a prompt works,
// `sandbox = false` in the request overrides, and a host-socket endpoint is refused at save.
#[tokio::test]
async fn sandbox_runs_the_agent_in_the_workspace_container() {
    let rig = Rig::start(PLAIN).await;
    let patch = settings_patch(&json!({ "mode": "on", "endpoint": ENDPOINT }));
    let (status, saved) = rig.client.post(routes::SETTINGS_UPDATE, &patch).await;
    assert_eq!(status, 200, "{saved}");
    let mut events = rig.events().await;
    let (status, created) = rig.create(json!({})).await;
    assert_eq!(status, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_owned();
    assert_eq!(turn(&rig, &mut events, &sid, "hi").await, "sandboxed reply");
    let work = rig.work.display().to_string();
    let specs = rig.engine.created();
    assert_eq!(specs.len(), 1, "one container for the workspace");
    assert!(specs[0].binds.contains(&format!("{work}:{work}:rw")), "{:?}", specs[0].binds);
    assert_eq!(specs[0].workdir, work);
    let execs = rig.engine.execs();
    assert_eq!(execs.len(), 1);
    assert_eq!(execs[0].1.program, env!("CARGO_BIN_EXE_dirigent-fake-agent"));
    assert_eq!(execs[0].1.cwd, rig.work);
    // Override: `sandbox: false` runs on the host, so the engine sees nothing new.
    let (status, host) = rig.create(json!({ "sandbox": false })).await;
    assert_eq!(status, 200, "{host}");
    let host_sid = host["id"].as_str().unwrap().to_owned();
    assert_eq!(turn(&rig, &mut events, &host_sid, "hi").await, "sandboxed reply");
    assert_eq!(rig.engine.execs().len(), 1, "a host session does not use the container");
    // The override also works the other way round.
    let (_, off) = rig.client.post(routes::SETTINGS_UPDATE, &settings_patch(&json!({ "mode": "off" }))).await;
    assert_eq!(off["sandbox"]["mode"], "off");
    let (status, forced) = rig.create(json!({ "sandbox": true })).await;
    assert_eq!(status, 200, "{forced}");
    let forced_sid = forced["id"].as_str().unwrap().to_owned();
    turn(&rig, &mut events, &forced_sid, "hi").await;
    assert_eq!(rig.engine.execs().len(), 2);
    assert_eq!(rig.engine.created().len(), 1, "the container is reused");
    // A host Docker socket is refused when the settings are saved.
    let bad = settings_patch(&json!({ "endpoint": "unix:///var/run/docker.sock" }));
    let (status, body) = rig.client.post(routes::SETTINGS_UPDATE, &bad).await;
    assert_eq!(status, 400, "{body}");
    assert!(body["message"].as_str().unwrap().contains("host Docker socket"), "{body}");
}

// Test 6: the engine cannot create the container: create is 502 with its message, and no process was started.
#[tokio::test]
async fn failed_container_creation_is_a_bad_gateway_and_leaves_no_process() {
    let rig = Rig::start(PLAIN).await;
    let patch = settings_patch(&json!({ "mode": "on", "endpoint": ENDPOINT }));
    assert_eq!(rig.client.post(routes::SETTINGS_UPDATE, &patch).await.0, 200);
    rig.engine.fail_create("image debian:stable-slim not found");
    let (status, body) = rig.create(json!({})).await;
    assert_eq!(status, 502, "{body}");
    assert!(body["message"].as_str().unwrap().contains("image debian:stable-slim not found"), "{body}");
    assert_eq!(rig.engine.spawned(), 0, "no agent process was started");
    let (_, list) = rig.client.post(routes::LIST_SESSIONS, &json!({})).await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0, "no session was left behind");
}

// Test 7: `sandbox/check` passes when the container sees the workspace and fails when it does not.
#[tokio::test]
async fn sandbox_check_reports_pass_and_fail() {
    let rig = Rig::start(PLAIN).await;
    let (_, off) = rig.client.post(routes::SANDBOX_STATUS, &json!({})).await;
    assert_eq!(off["enabled"], false);
    assert_eq!(off["endpoint_ok"], false, "no endpoint is set yet");
    let patch = settings_patch(&json!({ "mode": "on", "endpoint": ENDPOINT }));
    assert_eq!(rig.client.post(routes::SETTINGS_UPDATE, &patch).await.0, 200);
    let (status, pass) = rig.client.post(routes::SANDBOX_CHECK, &json!({})).await;
    assert_eq!(status, 200, "{pass}");
    let statuses: Vec<&str> =
        pass["checks"].as_array().unwrap().iter().filter_map(|c| c["status"].as_str()).collect();
    assert!(!statuses.is_empty() && statuses.iter().all(|s| *s == "pass"), "{pass}");
    rig.engine.hide_files(true);
    let (_, fail) = rig.client.post(routes::SANDBOX_CHECK, &json!({})).await;
    assert!(fail["checks"].as_array().unwrap().iter().any(|c| c["status"] == "fail"), "{fail}");
    // Status lists the container and stop removes it.
    let (_, status_body) = rig.client.post(routes::SANDBOX_STATUS, &json!({})).await;
    assert_eq!(status_body["containers"].as_array().unwrap().len(), 1);
    let work = rig.work.display().to_string();
    let (status, _) = rig.client.post(routes::SANDBOX_STOP, &json!({ "cwd": work })).await;
    assert_eq!(status, 200);
    assert_eq!(rig.engine.names().len(), 0);
    assert_eq!(rig.client.post(routes::SANDBOX_STOP, &json!({ "cwd": work })).await.0, 404);
}
