//! Acceptance tests for CS7: the Prime and Hermes read path into the merged schedule list.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};

use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse, DriverError, SessionHandle, StartSession};
use dirigent_fake_prime::{FakePrime, FakePrimeHandle, Scenario};
use dirigent_prime::Endpoint;
use dirigent_sched::heartbeat::{ReadSource, merged_rows, read_sources};
use dirigent_types::{
    AgentId, AgentInfo, AgentProtocol, AgentRef, ScheduleRow, ScheduleSource, ScheduleStatus, ScheduledJob,
};

type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the test double answers to `AgentRequest::Schedules`.
enum Reply {
    Jobs(Vec<ScheduledJob>),
    Fail(String),
}

/// A driver that answers `Schedules` from a fixed reply and counts the requests it gets.
struct Double {
    info: AgentInfo,
    reply: Reply,
    calls: AtomicUsize,
}

impl Double {
    fn new(protocol: AgentProtocol, reply: Reply) -> Self {
        let info = AgentInfo {
            id: AgentId::new("double"),
            name: "Double".to_owned(),
            protocol,
            available: true,
            description: None,
            runtime: None,
        };
        Self { info, reply, calls: AtomicUsize::new(0) }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl AgentDriver for Double {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> Fut<'_, Result<SessionHandle, DriverError>> {
        Box::pin(async { Err(DriverError::Unsupported("sessions".to_owned())) })
    }

    fn agent_request(
        &self,
        _profile: Option<String>,
        request: AgentRequest,
    ) -> Fut<'_, Result<AgentResponse, DriverError>> {
        Box::pin(async move {
            if request != AgentRequest::Schedules {
                return Err(DriverError::Unsupported(request.feature_name().to_owned()));
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.reply {
                Reply::Jobs(jobs) => Ok(AgentResponse::Schedules(jobs.clone())),
                Reply::Fail(message) => Err(DriverError::Protocol(message.clone())),
            }
        })
    }
}

fn cron_job(id: &str, name: &str, next_ms: Option<i64>) -> ScheduledJob {
    ScheduledJob {
        id: id.to_owned(),
        name: Some(name.to_owned()),
        schedule: "0 9 * * *".to_owned(),
        prompt: "daily".to_owned(),
        status: ScheduleStatus::Active,
        delivery: None,
        owner: None,
        next_run_at_ms: next_ms,
        last_run_at_ms: None,
        run_count: 0,
        last_error: None,
    }
}

fn agent() -> AgentRef {
    AgentRef { agent: AgentId::new("agent"), profile: None }
}

/// A Prime driver on a fake daemon that starts with the given heartbeat scenario.
fn prime_driver(scenario: Scenario) -> (FakePrimeHandle, PrimeDriver) {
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
    (fake, PrimeDriver::new(PrimeAgentConfig::new(info, endpoint)))
}

fn shipped_scenario() -> Scenario {
    Scenario::from_json(include_str!("../../dirigent-fake-prime/scenarios/heartbeats.json"))
        .expect("scenario")
}

/// Test 1: two Prime heartbeats (one active, one paused) and one Hermes cron job come out tagged prime, prime, hermes.
#[tokio::test]
async fn test1_prime_and_hermes_rows_are_tagged() {
    let (fake, prime) = prime_driver(shipped_scenario());
    let hermes = Double::new(
        AgentProtocol::Hermes,
        Reply::Jobs(vec![cron_job("cron-1", "Morning", Some(1_796_634_000_000))]),
    );
    let agent = agent();
    let read = read_sources(&[
        ReadSource { driver: &prime, agent: &agent, heartbeats: true },
        ReadSource { driver: &hermes, agent: &agent, heartbeats: true },
    ])
    .await;
    fake.stop();

    assert!(read.errors.is_empty(), "errors: {:?}", read.errors);
    let sources: Vec<ScheduleSource> = read.rows.iter().map(|row| row.source).collect();
    assert_eq!(sources, [ScheduleSource::Prime, ScheduleSource::Prime, ScheduleSource::Hermes]);
    let paused = read.rows.iter().find(|row| row.id == "hb-0002").expect("paused row");
    assert!(paused.paused);
    let active = read.rows.iter().find(|row| row.id == "hb-0001").expect("active row");
    assert!(!active.paused);
    assert_eq!(hermes.calls(), 1);
}

/// Test 2: a Hermes-only agent without heartbeats is never asked; no rows and no error.
#[tokio::test]
async fn test2_no_heartbeats_capability_means_no_request() {
    let hermes = Double::new(AgentProtocol::Hermes, Reply::Jobs(vec![cron_job("cron-1", "Morning", None)]));
    let agent = agent();
    let read = read_sources(&[ReadSource { driver: &hermes, agent: &agent, heartbeats: false }]).await;

    assert_eq!(read.rows.len(), 0);
    assert_eq!(read.errors.len(), 0);
    assert_eq!(hermes.calls(), 0, "driver must not receive Schedules");
}

/// Test 3: a Prime protocol error is one `prime` entry in `errors`; the Hermes rows are still present.
#[tokio::test]
async fn test3_prime_error_keeps_hermes_rows() {
    let prime = Double::new(AgentProtocol::Prime, Reply::Fail("daemon is down".to_owned()));
    let hermes = Double::new(
        AgentProtocol::Hermes,
        Reply::Jobs(vec![cron_job("cron-1", "Morning", Some(1_796_634_000_000))]),
    );
    let agent = agent();
    let read = read_sources(&[
        ReadSource { driver: &prime, agent: &agent, heartbeats: true },
        ReadSource { driver: &hermes, agent: &agent, heartbeats: true },
    ])
    .await;

    assert_eq!(read.errors.len(), 1);
    assert_eq!(read.errors[0].source, ScheduleSource::Prime);
    assert!(read.errors[0].message.contains("daemon is down"), "message: {}", read.errors[0].message);
    assert_eq!(read.rows.len(), 1);
    assert_eq!(read.rows[0].source, ScheduleSource::Hermes);
}

/// Test 4: the fixture has an unknown extra field and a `nextRunAt` of null. It parses without a panic, gets no next
/// run, and the merge puts it last.
#[tokio::test]
async fn test4_null_next_run_sorts_last() {
    let text = include_str!("fixtures/prime_heartbeats.json");
    let file: serde_json::Value = serde_json::from_str(text).expect("fixture JSON");
    let jobs: Vec<serde_json::Value> = file["heartbeats"]
        .as_array()
        .expect("heartbeats array")
        .iter()
        .map(|row| row["job"].clone())
        .collect();
    let scenario = Scenario { heartbeats: jobs, ..Scenario::default() };
    let (fake, prime) = prime_driver(scenario);
    let agent = agent();
    let read = read_sources(&[ReadSource { driver: &prime, agent: &agent, heartbeats: true }]).await;
    fake.stop();

    assert!(read.errors.is_empty(), "errors: {:?}", read.errors);
    assert_eq!(read.rows.len(), 1);
    assert_eq!(read.rows[0].next_run_utc, None);
    assert_eq!(read.rows[0].schedule, "every 15m");

    let hermes = [ScheduleRow {
        source: ScheduleSource::Hermes,
        id: "cron-1".to_owned(),
        label: "Morning".to_owned(),
        schedule: "0 9 * * *".to_owned(),
        next_run_utc: Some("2026-12-07T09:00:00Z".to_owned()),
        paused: false,
    }];
    let merged = merged_rows(&[], &hermes, &read.rows);
    assert_eq!(merged.last().expect("row").source, ScheduleSource::Prime);
}
