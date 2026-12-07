//! Acceptance tests of `CS15b`: `GET schedules` merges the agent drivers' read sources, a failing source is reported
//! in `errors` without failing the list, and the injected clock with `tick` fires a due automation through the router.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod support;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse, DriverError, SessionHandle, StartSession};
use dirigent_fake_prime::{FakePrime, Scenario};
use dirigent_prime::Endpoint;
use dirigent_protocol::routes;
use dirigent_sched::scheduler::WallClock;
use dirigent_types::{AgentBinding, AgentId, AgentInfo, AgentProtocol, AutomationDraft, RunState};
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::{Client, TestOptions, TestServer};

type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A clock the test moves by hand.
struct ManualWall(Mutex<DateTime<Utc>>);

impl ManualWall {
    fn at(instant: DateTime<Utc>) -> Arc<Self> {
        Arc::new(Self(Mutex::new(instant)))
    }

    fn set(&self, instant: DateTime<Utc>) {
        *self.0.lock().unwrap() = instant;
    }
}

impl WallClock for ManualWall {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

/// A Hermes-protocol driver whose schedule read always fails with text that must not reach a response.
struct Failing {
    info: AgentInfo,
}

impl AgentDriver for Failing {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> Fut<'_, Result<SessionHandle, DriverError>> {
        Box::pin(async { Err(DriverError::Unsupported("sessions".to_owned())) })
    }

    fn agent_request(
        &self,
        _profile: Option<String>,
        _request: AgentRequest,
    ) -> Fut<'_, Result<AgentResponse, DriverError>> {
        Box::pin(async { Err(DriverError::Protocol("/home/leak/private daemon is down".to_owned())) })
    }
}

/// Starts a server with a project root, the given agents and an optional clock. Returns the server, the paired
/// client, the canonical root and the temporary directory that must stay alive.
async fn start(
    agents: Vec<Arc<dyn AgentDriver>>,
    clock: Option<Arc<dyn WallClock>>,
) -> (TestServer, Client, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tmp");
    let root = std::fs::canonicalize(dir.path()).expect("canonical").to_str().expect("utf8").to_owned();
    let settings = json!({ "general": { "project_roots": [root.clone()] } });
    let mut options =
        TestOptions { settings: Some(settings), agents: Some(agents), ..TestOptions::default() };
    options.clock = clock;
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    (server, client, root, dir)
}

/// A valid automation draft as JSON.
fn draft(name: &str, cwd: &str, cron: Option<&str>) -> Value {
    serde_json::to_value(AutomationDraft {
        id: None,
        name: name.to_owned(),
        prompt: "Check the build.".to_owned(),
        agent: AgentBinding::default(),
        cwd: cwd.to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: cron.map(str::to_owned),
        enabled: true,
    })
    .expect("draft json")
}

/// GET with the session cookie; answers the status and the parsed body.
async fn get(client: &Client, path: &str) -> (u16, Value) {
    let (status, bytes) = client.get_bytes(path).await;
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Test 1: a fake Prime heartbeat is read through the driver and listed with source `prime`; no error is reported.
#[tokio::test]
async fn t01_fake_prime_heartbeat_is_listed_with_source_prime() {
    let scenario = Scenario::from_json(include_str!("../../dirigent-fake-prime/scenarios/heartbeats.json"))
        .expect("scenario");
    let fake = FakePrime::start(scenario);
    let info = AgentInfo {
        id: AgentId::new("prime"),
        name: "Prime".to_owned(),
        protocol: AgentProtocol::Prime,
        available: true,
        description: None,
        runtime: None,
    };
    let endpoint = Endpoint::new(fake.socket.clone(), PathBuf::from("/nonexistent/prime-agent"));
    let prime: Arc<dyn AgentDriver> = Arc::new(PrimeDriver::new(PrimeAgentConfig::new(info, endpoint)));
    let (_server, client, _root, _dir) = start(vec![prime], None).await;

    let (status, body) = get(&client, routes::SCHEDULES).await;
    fake.stop();

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["errors"].as_array().map(Vec::len), Some(0), "{body}");
    let rows = body["rows"].as_array().expect("rows");
    assert!(rows.iter().any(|row| row["source"] == "prime"), "{rows:?}");
}

/// Test 2: a failing source adds one entry to `errors` with fixed text, and the automations are still listed.
#[tokio::test]
async fn t02_failing_source_is_reported_and_automations_still_list() {
    let failing: Arc<dyn AgentDriver> = Arc::new(Failing {
        info: AgentInfo {
            id: AgentId::new("broken-src"),
            name: "Broken".to_owned(),
            protocol: AgentProtocol::Hermes,
            available: true,
            description: None,
            runtime: None,
        },
    });
    let (_server, client, root, _dir) = start(vec![failing], None).await;
    let (status, created) =
        client.post_json(routes::AUTOMATIONS, &draft("Still listed", &root, Some("0 9 * * *"))).await;
    assert_eq!(status, 200, "{created}");

    let (status, body) = get(&client, routes::SCHEDULES).await;
    assert_eq!(status, 200, "{body}");
    let errors = body["errors"].as_array().expect("errors");
    assert_eq!(errors.len(), 1, "{body}");
    assert_eq!(errors[0]["source"], "hermes");
    let message = errors[0]["message"].as_str().expect("message");
    assert!(!message.contains("leak") && !message.contains("daemon"), "raw driver text leaked: {message}");
    let rows = body["rows"].as_array().expect("rows");
    assert!(
        rows.iter().any(|row| row["source"] == "automation" && row["label"] == "Still listed"),
        "{rows:?}"
    );
}

/// Test 3: with the injected clock, `tick` fires a due automation exactly once through the real router. Before the
/// due instant nothing fires; after it one run starts, succeeds, and a second tick at the same instant fires nothing.
#[tokio::test]
async fn t03_injected_clock_and_tick_fire_a_due_automation_once() {
    let mock = MockDriver::new("mock", true);
    let prompts = mock.prompts();
    let manual = ManualWall::at(Utc.with_ymd_and_hms(2026, 12, 7, 7, 0, 0).single().expect("instant"));
    let clock: Arc<dyn WallClock> = manual.clone();
    let (server, client, root, _dir) = start(vec![mock.arc()], Some(clock)).await;
    let (status, created) =
        client.post_json(routes::AUTOMATIONS, &draft("Morning", &root, Some("0 9 * * *"))).await;
    assert_eq!(status, 200, "{created}");
    let sched = server.app.sched.clone().expect("scheduler opened");

    let early = sched.tick().await;
    assert!(early.runs.is_empty(), "nothing is due at 07:00 UTC");

    manual.set(Utc.with_ymd_and_hms(2026, 12, 7, 8, 30, 0).single().expect("instant"));
    let due = sched.tick().await;
    assert_eq!(due.runs.len(), 1, "errors: {:?}", due.errors);
    let task = due.runs.into_iter().next().expect("one run");
    let outcome = tokio::time::timeout(Duration::from_secs(5), task.handle)
        .await
        .expect("run finishes")
        .expect("join")
        .expect("run outcome");
    assert_eq!(outcome.state, RunState::Succeeded, "{:?}", outcome.error);

    let again = sched.tick().await;
    assert!(again.runs.is_empty(), "a fired automation is not due again at the same instant");
    assert_eq!(prompts.snapshot().len(), 1, "the automation prompt is sent once");
}
