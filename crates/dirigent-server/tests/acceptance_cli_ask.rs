//! Acceptance tests of the CLI ask route (`POST /api/v1/cli/ask`): new and continued sessions, refusals, pairing,
//! the prompt size bound and the read-only imported session.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::doc_markdown,
    clippy::needless_continue,
    clippy::assert_is_empty
)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_store::Store;
use dirigent_types::{AgentCapabilities, PromptInput, SessionId};
use serde_json::{Value, json};
use support::mock::{MockDriver, Recorder};
use support::ws::Events;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(30);

/// A started server whose `mock` agent records its prompts.
async fn recording_server() -> (TestServer, Recorder<PromptInput>) {
    let caps = AgentCapabilities { cancel: true, ..AgentCapabilities::default() };
    let driver = MockDriver::builder("mock").capabilities(caps).build();
    let prompts = driver.prompts();
    let options = TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() };
    (TestServer::start_with(options).await, prompts)
}

fn is_idle(v: &Value) -> bool {
    v["type"] == "event"
        && v["event"]["kind"]["type"] == "state_changed"
        && v["event"]["kind"]["data"]["state"] == "idle"
}

/// Asks once and checks the answer has a session and a turn.
async fn ask(client: &Client, body: Value) -> (u16, Value) {
    client.post_json(routes::CLI_ASK, &body).await
}

#[tokio::test]
async fn ask_creates_a_session_and_a_turn() {
    let (server, prompts) = recording_server().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let (status, reply) = ask(&client, json!({ "agent": "mock", "prompt": "hello" })).await;
    assert_eq!(status, 200, "{reply}");
    let session = reply["session"].as_str().expect("session").to_owned();
    assert!(!reply["turn"].as_str().expect("turn").is_empty());
    events.wait_for("idle", is_idle, LIMIT).await;
    let sent = prompts.snapshot();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text, "hello");
    let stored = Store::open(&server.data_dir.join("dirigent.sqlite3"))
        .expect("store")
        .get_session(&SessionId::new(session))
        .expect("get");
    assert!(stored.is_some(), "the new session is stored");
}

#[tokio::test]
async fn ask_with_unknown_agent_is_refused() {
    let (server, prompts) = recording_server().await;
    let client = Client::pair(&server).await;
    let (status, reply) = ask(&client, json!({ "agent": "nope", "prompt": "hello" })).await;
    assert_eq!(status, 404, "{reply}");
    assert_eq!(reply["code"], "not_found");
    assert!(prompts.snapshot().is_empty());
}

#[tokio::test]
async fn ask_without_pairing_is_401() {
    let (server, _prompts) = recording_server().await;
    let http = reqwest::Client::new();
    let resp = http
        .post(server.url(routes::CLI_ASK))
        .header("content-type", "application/json")
        .body(json!({ "agent": "mock", "prompt": "hello" }).to_string())
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status().as_u16(), 401);
}

#[tokio::test]
async fn second_ask_continues_the_session() {
    let (server, prompts) = recording_server().await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let (_, first) = ask(&client, json!({ "agent": "mock", "prompt": "one" })).await;
    events.wait_for("idle", is_idle, LIMIT).await;
    let session = first["session"].as_str().expect("session").to_owned();
    let (status, second) =
        ask(&client, json!({ "agent": "mock", "prompt": "two", "session": session })).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["session"], session.as_str());
    events.wait_for("idle again", is_idle, LIMIT).await;
    let texts: Vec<String> = prompts.snapshot().into_iter().map(|p| p.text).collect();
    assert_eq!(texts, vec!["one".to_owned(), "two".to_owned()]);
}

#[tokio::test]
async fn oversize_prompt_is_refused() {
    let (server, prompts) = recording_server().await;
    let client = Client::pair(&server).await;
    let big = "x".repeat(dirigent_server::cli_routes::MAX_PROMPT_BYTES + 1);
    let (status, reply) = ask(&client, json!({ "agent": "mock", "prompt": big })).await;
    assert_eq!(status, 400, "{reply}");
    assert_eq!(reply["code"], "bad_request");
    assert!(prompts.snapshot().is_empty());
}

#[tokio::test]
async fn prompt_to_imported_session_is_409() {
    let (server, prompts) = recording_server().await;
    let client = Client::pair(&server).await;
    let store = Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("store");
    let id = SessionId::new("imported-session".to_owned());
    let info = dirigent_types::SessionInfo {
        id: id.clone(),
        agent_id: dirigent_types::AgentId::new("mock".to_owned()),
        title: "imported".to_owned(),
        cwd: server.data_dir.display().to_string(),
        state: dirigent_types::SessionState::Idle,
        created_at_ms: 1,
        updated_at_ms: 1,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    };
    store.insert_session(&info).expect("insert");
    store.set_session_origin(&id, None, "imported").expect("origin");
    let (status, reply) =
        ask(&client, json!({ "agent": "mock", "prompt": "hi", "session": "imported-session" })).await;
    assert_eq!(status, 409, "{reply}");
    assert!(prompts.snapshot().is_empty());
}
