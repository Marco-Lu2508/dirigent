//! Acceptance tests for CV-25: lazy and explicit session resume from the store.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::doc_markdown,
    clippy::needless_continue,
    clippy::assert_is_empty
)]
mod support;

use std::time::Duration;

use dirigent_drivers::{AgentDriver, DriverError, SessionHandle, StartSession};
use dirigent_protocol::routes;
use dirigent_store::Store;
use dirigent_types::{AgentCapabilities, AgentInfo, PromptInput, SessionId, SessionState};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use support::mock::{MockDriver, Recorder};
use support::ws::Events;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(30);

fn is_kind(v: &Value, kind: &str) -> bool {
    v["type"] == "event" && v["event"]["kind"]["type"] == kind
}

fn is_state(v: &Value, state: &str) -> bool {
    is_kind(v, "state_changed") && v["event"]["kind"]["data"]["state"] == state
}

fn is_idle(v: &Value) -> bool {
    is_state(v, "idle")
}

/// A mock that records its starts and prompts and keeps agent session ids; `restores` sets the resume notice level.
fn resumable_driver(restores: bool) -> (MockDriver, Recorder<StartSession>, Recorder<PromptInput>) {
    let driver = MockDriver::builder("mock")
        .capabilities(AgentCapabilities { cancel: true, ..AgentCapabilities::default() })
        .agent_session_ids(true)
        .restores(restores)
        .build();
    let starts = driver.starts();
    let prompts = driver.prompts();
    (driver, starts, prompts)
}

async fn start_with_driver(driver: MockDriver, dir: Option<tempfile::TempDir>) -> TestServer {
    TestServer::start_with(TestOptions {
        agents: Some(vec![driver.arc()]),
        data_dir: dir,
        ..TestOptions::default()
    })
    .await
}

async fn create_idle(client: &Client, events: &mut Events) -> String {
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().expect("id").to_owned();
    events.wait_for("idle", is_idle, LIMIT).await;
    id
}

async fn prompt(client: &Client, id: &str, text: &str) -> (u16, Value) {
    client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text })).await
}

/// The session's transcript items as (kind, text) pairs; notices carry their text.
async fn transcript(client: &Client, id: &str) -> Vec<(String, String)> {
    let (status, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            let kind = item["type"].as_str().unwrap_or_default().to_owned();
            let text = item["text"].as_str().unwrap_or_default().to_owned();
            (kind, text)
        })
        .collect()
}

/// Test 1: a prompt to a stored session with no live driver starts it resuming the earlier agent session.
#[tokio::test]
async fn lazy_resume_passes_the_stored_agent_session_and_keeps_the_transcript_order() {
    let (driver, _starts, _prompts) = resumable_driver(true);
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    let (status, body) = prompt(&client, &id, "first").await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("first turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    let dir = server.shutdown();
    let (driver, starts, prompts) = resumable_driver(true);
    let restarted = start_with_driver(driver, Some(dir)).await;
    let client = Client::pair(&restarted).await;
    let (status, body) = prompt(&client, &id, "second").await;
    assert_eq!(status, 200, "{body}");

    let mut waited = 0;
    while prompts.snapshot().len() < 2 && waited < 300 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        waited += 1;
    }
    let all = starts.snapshot();
    assert_eq!(all.len(), 1, "one start after the restart");
    assert_eq!(all[0].resume.as_ref().map(|b| b.agent_session_id.as_str()), Some("mock-mock"));
    let texts: Vec<String> = prompts.snapshot().into_iter().map(|p| p.text).collect();
    assert_eq!(texts, ["second"]);

    let items = transcript(&client, &id).await;
    let kinds: Vec<&str> = items.iter().map(|(kind, _)| kind.as_str()).collect();
    let user_texts: Vec<&str> =
        items.iter().filter(|(k, _)| k == "user_message").map(|(_, t)| t.as_str()).collect();
    assert_eq!(user_texts, ["first", "second"], "transcript kinds {kinds:?}");
    let first_user = items.iter().position(|(k, t)| k == "user_message" && t == "first").expect("first");
    let second_user = items.iter().position(|(k, t)| k == "user_message" && t == "second").expect("second");
    assert!(first_user < second_user);
    assert!(items.iter().any(|(k, _)| k == "notice"), "restore notice present: {kinds:?}");
}

/// Test 2: RESUME_SESSION on a session that was running at the restart: Starting then Idle; a second call is 409.
#[tokio::test]
async fn explicit_resume_of_a_failed_session_reaches_idle_and_refuses_a_second_call() {
    let (driver, _starts, _prompts) = resumable_driver(true);
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    let (status, _) = prompt(&client, &id, "slow work").await;
    assert_eq!(status, 200);
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;

    let dir = server.shutdown();
    let (driver, _starts, _prompts) = resumable_driver(true);
    let restarted = start_with_driver(driver, Some(dir)).await;
    let client = Client::pair(&restarted).await;
    let mut events = Events::open(&restarted, None).await;

    let (status, body) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("starting", |v| is_state(v, "starting"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;
    let (status, _) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 409);
}

/// Test 3: a mock that does not restore gives a warning notice and a working session.
#[tokio::test]
async fn a_non_restoring_agent_gets_a_warning_and_still_works() {
    let (driver, _starts, _prompts) = resumable_driver(false);
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "first").await;
    events.wait_for("first turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    let dir = server.shutdown();
    let (driver, starts, prompts2) = resumable_driver(false);
    let restarted = start_with_driver(driver, Some(dir)).await;
    let client = Client::pair(&restarted).await;
    let (status, body) = prompt(&client, &id, "second").await;
    assert_eq!(status, 200, "{body}");
    let mut waited = 0;
    while prompts2.snapshot().is_empty() && waited < 300 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        waited += 1;
    }
    assert_eq!(starts.snapshot().len(), 1);
    assert_eq!(prompts2.snapshot().len(), 1);
    let items = transcript(&client, &id).await;
    assert!(items.iter().any(|(k, _)| k == "notice"), "a notice: {items:?}");
}

/// Test 4: a mock without agent session ids: no resume spec, the server's warning notice, a working session.
#[tokio::test]
async fn a_session_without_an_agent_id_starts_fresh_with_the_server_notice() {
    let driver = MockDriver::builder("mock")
        .capabilities(AgentCapabilities { cancel: true, ..AgentCapabilities::default() })
        .build();
    let starts = driver.starts();
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "first").await;
    events.wait_for("first turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    let dir = server.shutdown();
    let driver = MockDriver::builder("mock")
        .capabilities(AgentCapabilities { cancel: true, ..AgentCapabilities::default() })
        .build();
    let restarted_starts = driver.starts();
    let restarted = start_with_driver(driver, Some(dir)).await;
    let client = Client::pair(&restarted).await;
    let (status, _) = prompt(&client, &id, "second").await;
    assert_eq!(status, 200);
    let mut waited = 0;
    while restarted_starts.snapshot().is_empty() && waited < 300 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        waited += 1;
    }
    assert_eq!(starts.snapshot().len(), 1);
    let resumed = restarted_starts.snapshot();
    assert_eq!(resumed.len(), 1);
    assert!(resumed[0].resume.is_none(), "no resume spec without a stored agent session");
    let items = transcript(&client, &id).await;
    let warned = items.iter().any(|(k, t)| {
        k == "notice"
            && t == "No earlier agent session is stored; the conversation continues with a fresh context."
    });
    assert!(warned, "server warning notice: {items:?}");
}

/// Test 5: archived 409, unknown 404, agent missing from the new configuration 502 naming the agent.
#[tokio::test]
async fn refusals_for_archived_unknown_and_unconfigured_sessions() {
    let (driver, _starts, _prompts) = resumable_driver(true);
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;

    let (status, _) = client.post_json(routes::ARCHIVE_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    let (status, body) = prompt(&client, &id, "after archive").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["message"], "Restore the session first.");

    let (status, _) = prompt(&client, "no-such-session", "hello").await;
    assert_eq!(status, 404);

    let (status, _) = client.post_json(routes::RESTORE_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    let dir = server.shutdown();
    let other = MockDriver::new("other", true).arc();
    let restarted = TestServer::start_with(TestOptions {
        agents: Some(vec![other]),
        data_dir: Some(dir),
        ..TestOptions::default()
    })
    .await;
    let client = Client::pair(&restarted).await;
    let (status, body) = prompt(&client, &id, "hello").await;
    assert_eq!(status, 502, "{body}");
    assert!(body["message"].as_str().unwrap_or_default().contains("mock"), "{body}");
}

/// Test 6: two parallel prompts to a closed session start the agent once; one is accepted, the other answers 409.
#[tokio::test]
async fn parallel_prompts_to_a_closed_session_start_the_agent_once() {
    let (driver, _starts, _prompts) = resumable_driver(true);
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "first").await;
    events.wait_for("first turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    let dir = server.shutdown();
    let (driver, restart_starts, _prompts) = resumable_driver(true);
    let restarted = start_with_driver(driver, Some(dir)).await;
    let client = std::sync::Arc::new(Client::pair(&restarted).await);
    let a = {
        let client = std::sync::Arc::clone(&client);
        let id = id.clone();
        tokio::spawn(async move { prompt(&client, &id, "slow a").await })
    };
    let b = {
        let client = std::sync::Arc::clone(&client);
        let id = id.clone();
        tokio::spawn(async move { prompt(&client, &id, "slow b").await })
    };
    let (ra, rb) = (a.await.expect("join a"), b.await.expect("join b"));
    let mut codes = [ra.0, rb.0];
    codes.sort_unstable();
    assert_eq!(codes, [200, 409], "one accepted, one refused");
    assert_eq!(restart_starts.snapshot().len(), 1, "the agent started once");
}

fn texts(prompts: &Recorder<PromptInput>) -> Vec<String> {
    prompts.snapshot().into_iter().map(|p| p.text).collect()
}

/// Waits until the agent has received `count` prompts, failing after the wait limit.
async fn wait_for_prompts(prompts: &Recorder<PromptInput>, count: usize) {
    let deadline = tokio::time::Instant::now() + LIMIT;
    while prompts.snapshot().len() < count {
        assert!(
            tokio::time::Instant::now() < deadline,
            "agent received {} prompts, wanted {count}",
            prompts.snapshot().len()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Test 7: QUEUE_RESUME on a session that failed at the restart starts it and sends the queued messages in order.
#[tokio::test]
async fn queue_resume_on_a_stopped_session_resumes_it_and_sends_the_first_message() {
    let (driver, _starts, _prompts) = resumable_driver(true);
    let server = start_with_driver(driver, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "slow work").await;
    events.wait_for("running", |v| is_state(v, "running"), LIMIT).await;
    for text in ["first", "second"] {
        let (status, body) =
            client.post_json(routes::QUEUE_ADD, &json!({ "session_id": id, "text": text })).await;
        assert_eq!(status, 200, "{body}");
    }

    let dir = server.shutdown();
    let (driver, starts, prompts) = resumable_driver(true);
    let restarted = start_with_driver(driver, Some(dir)).await;
    let client = Client::pair(&restarted).await;
    let (status, body) = client.post_json(routes::QUEUE_RESUME, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    wait_for_prompts(&prompts, 2).await;
    assert_eq!(texts(&prompts), ["first", "second"]);
    assert_eq!(starts.snapshot().len(), 1, "the stopped session was started once");
}

/// A driver whose first `failures` starts are refused; later starts go to the mock.
#[derive(Debug)]
struct FlakyDriver {
    inner: MockDriver,
    failures: AtomicUsize,
}

impl AgentDriver for FlakyDriver {
    fn info(&self) -> &AgentInfo {
        self.inner.info()
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        let refused =
            self.failures.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok();
        if refused {
            return Box::pin(async { Err(DriverError::Spawn("the test agent refused to start".to_owned())) });
        }
        self.inner.start_session(params)
    }
}

/// Test 8: a start the agent refuses answers 502 and leaves the session Failed; the next call starts it again.
#[tokio::test]
async fn a_start_failure_leaves_the_session_failed_and_a_later_call_retries() {
    let (first, _starts, _prompts) = resumable_driver(true);
    let server = start_with_driver(first, None).await;
    let client = Client::pair(&server).await;
    let mut events = Events::open(&server, None).await;
    let id = create_idle(&client, &mut events).await;
    prompt(&client, &id, "first").await;
    events.wait_for("turn ended", |v| is_kind(v, "turn_ended"), LIMIT).await;
    events.wait_for("idle", is_idle, LIMIT).await;

    let dir = server.shutdown();
    let inner = MockDriver::builder("mock")
        .capabilities(AgentCapabilities { cancel: true, ..AgentCapabilities::default() })
        .agent_session_ids(true)
        .restores(true)
        .build();
    let starts = inner.starts();
    let flaky = FlakyDriver { inner, failures: AtomicUsize::new(1) };
    let options = TestOptions {
        agents: Some(vec![Arc::new(flaky) as Arc<dyn AgentDriver>]),
        data_dir: Some(dir),
        ..TestOptions::default()
    };
    let restarted = TestServer::start_with(options).await;
    let client = Client::pair(&restarted).await;
    let mut events = Events::open(&restarted, None).await;

    let (status, body) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 502, "{body}");
    assert!(body.to_string().contains("refused to start"), "{body}");
    let store = Store::open(&restarted.data_dir.join("dirigent.sqlite3")).expect("store");
    let stored = store.get_session(&SessionId::new(id.clone())).expect("read").expect("session");
    assert!(matches!(stored.state, SessionState::Failed { .. }), "stored state {:?}", stored.state);
    assert!(starts.snapshot().is_empty(), "a refused start is not recorded by the mock");

    let (status, body) = client.post_json(routes::RESUME_SESSION, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{body}");
    events.wait_for("idle after retry", is_idle, LIMIT).await;
    assert_eq!(starts.snapshot().len(), 1, "the retry started the agent once");
}
