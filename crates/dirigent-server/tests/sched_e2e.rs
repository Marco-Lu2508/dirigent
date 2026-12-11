//! CS16: the six steps of P3 scheduling driven end to end through the real HTTP router, with fake agents, the real
//! `Scheduler`, and a real secret store in a temporary data directory. Time is injected and no test sleeps.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod support;

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use dirigent_drivers::AgentDriver;
use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_fake_prime::{FakePrime, Scenario};
use dirigent_prime::Endpoint;
use dirigent_protocol::routes;
use dirigent_sched::notify::{PushError, PushSender, Resolver, Subscription};
use dirigent_sched::scheduler::WallClock;
use dirigent_types::{AgentBinding, AgentId, AgentInfo, AgentProtocol, AutomationDraft, RunState};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::{Client, TestOptions, TestServer};
use tracing_subscriber::fmt::MakeWriter;

/// The injected start of the run: 10:00 UTC (11:00 Berlin), so the first `*/5` fire is 10:05 UTC.
const START: &str = "2026-12-07T10:00:00Z";
const ENDPOINT: &str = "https://push.example.test/send/cs16-sub";

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).expect("instant").with_timezone(&Utc)
}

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

/// Records every payload the notifier sends. It never touches the network.
#[derive(Default)]
struct Recording(Mutex<Vec<Vec<u8>>>);

impl Recording {
    fn payloads(&self) -> Vec<Vec<u8>> {
        self.0.lock().unwrap().clone()
    }
}

impl PushSender for Recording {
    fn send<'a>(&'a self, _sub: &'a Subscription, payload: &'a [u8]) -> BoxFuture<'a, Result<(), PushError>> {
        Box::pin(async move {
            self.0.lock().unwrap().push(payload.to_vec());
            Ok(())
        })
    }
}

/// Answers every host with a public address, so no real DNS lookup happens.
struct PublicResolver;

impl Resolver for PublicResolver {
    fn resolve(&self, _host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        Ok(vec![SocketAddr::from(([93, 184, 216, 34], port))])
    }
}

/// Every line the process logs while this binary runs, for the endpoint check. Installed once, process-global.
static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static INSTALL: Once = Once::new();

struct LogBuf;

impl io::Write for LogBuf {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct LogMaker;

impl<'a> MakeWriter<'a> for LogMaker {
    type Writer = LogBuf;

    fn make_writer(&'a self) -> LogBuf {
        LogBuf
    }
}

fn capture_logs() {
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogMaker)
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

fn captured_logs() -> String {
    String::from_utf8_lossy(&LOG.lock().unwrap()).into_owned()
}

/// Options of every server in this file: one project root, the given agents, and the three seams.
fn options(
    root: &str,
    agents: Vec<Arc<dyn AgentDriver>>,
    wall: &Arc<ManualWall>,
    sink: &Arc<Recording>,
    data_dir: Option<tempfile::TempDir>,
) -> TestOptions {
    TestOptions {
        settings: Some(json!({ "general": { "project_roots": [root] } })),
        agents: Some(agents),
        data_dir,
        clock: Some(Arc::clone(wall) as Arc<dyn WallClock>),
        push_sender: Some(Arc::clone(sink) as Arc<dyn PushSender>),
        resolver: Some(Arc::new(PublicResolver) as Arc<dyn Resolver>),
        ..TestOptions::default()
    }
}

/// A valid automation draft as JSON, from the shared type so the field names are the real ones.
fn draft(name: &str, cwd: &str, cron: Option<&str>, prompt: &str) -> Value {
    serde_json::to_value(AutomationDraft {
        id: None,
        name: name.to_owned(),
        prompt: prompt.to_owned(),
        agent: AgentBinding::default(),
        cwd: cwd.to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: cron.map(str::to_owned),
        enabled: true,
    })
    .expect("draft json")
}

async fn get(client: &Client, path: &str) -> (u16, Value) {
    let (status, bytes) = client.get_bytes(path).await;
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn put(client: &Client, path: &str, body: &Value) -> (u16, Value) {
    let resp = client
        .http
        .put(format!("{}{path}", client.base))
        .header(dirigent_protocol::CSRF_HEADER, &client.csrf)
        .json(body)
        .send()
        .await
        .expect("put");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

async fn runs_json(client: &Client, automation: &str) -> Value {
    get(client, &routes::AUTOMATION_RUNS.replace("{id}", automation)).await.1
}

fn state_of(run: &Value) -> RunState {
    serde_json::from_value(run["state"].clone()).expect("run state")
}

/// Polls the run history of `automation` until its newest run has `want`. The bound is a hang guard, not a timer.
async fn wait_for_state(client: &Client, automation: &str, want: RunState) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let runs = runs_json(client, automation).await;
        let newest_matches =
            runs["items"].as_array().and_then(|items| items.first()).is_some_and(|run| state_of(run) == want);
        if newest_matches {
            return runs;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {want:?}: {runs}");
        tokio::task::yield_now().await;
    }
}

/// Polls until the recording sink holds `count` payloads.
async fn wait_for_sends(sink: &Recording, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while sink.payloads().len() < count {
        assert!(Instant::now() < deadline, "timed out waiting for {count} push sends");
        tokio::task::yield_now().await;
    }
}

/// Step 2b of the end-to-end test: a second scheduler instance that read the automation before the first one advanced
/// it sees the same due fire. Simulated by putting `next_run_utc` back to the fire instant and ticking again: the claim
/// must insert nothing, and the run list must still hold exactly one run.
async fn replayed_fire_inserts_nothing(
    server: &TestServer,
    client: &Client,
    sched: &dirigent_sched::scheduler::Scheduler,
    timed_id: &str,
) {
    let fire_ms = at("2026-12-07T10:05:00Z").timestamp_millis();
    let db = rusqlite::Connection::open(server.data_dir.join("dirigent.sqlite3")).expect("open database");
    db.busy_timeout(Duration::from_secs(5)).expect("busy timeout");
    let reset = db
        .execute(
            "UPDATE automations SET next_run_utc = ?1 WHERE id = ?2",
            rusqlite::params![fire_ms, timed_id],
        )
        .expect("reset next_run_utc");
    assert_eq!(reset, 1, "the cron automation row was reset");
    drop(db);
    let replay = sched.tick().await;
    assert!(replay.runs.is_empty(), "the same fire is not claimed a second time: {} runs", replay.runs.len());
    let runs = runs_json(client, timed_id).await;
    assert_eq!(
        runs["items"].as_array().map(Vec::len),
        Some(1),
        "still one run after the replayed tick: {runs}"
    );
}

#[tokio::test]
async fn cs16_end_to_end_with_fake_agents() {
    capture_logs();
    let root_dir = tempfile::tempdir().expect("tmp");
    let root = std::fs::canonicalize(root_dir.path()).expect("canonical").to_str().expect("utf8").to_owned();
    let mock = MockDriver::builder("mock").agent_session_ids(true).build();
    let sink = Arc::new(Recording::default());
    let wall = ManualWall::at(at(START));

    // Fake Prime with one heartbeat (step 6). The fake driver is second, so the first driver runs the fires.
    let scenario = Scenario::from_json(include_str!("../../dirigent-fake-prime/scenarios/heartbeats.json"))
        .expect("scenario");
    let fake = FakePrime::start(scenario);
    let prime_info = AgentInfo {
        id: AgentId::new("prime"),
        name: "Prime".to_owned(),
        protocol: AgentProtocol::Prime,
        available: true,
        description: None,
        runtime: None,
    };
    let endpoint = Endpoint::new(fake.socket.clone(), PathBuf::from("/nonexistent/prime-agent"));
    let prime: Arc<dyn AgentDriver> = Arc::new(PrimeDriver::new(PrimeAgentConfig::new(prime_info, endpoint)));
    let agents = || vec![mock.clone().arc(), Arc::clone(&prime)];

    let server = TestServer::start_with(options(&root, agents(), &wall, &sink, None)).await;
    let client = Client::pair(&server).await;
    let sched = server.app.sched.clone().expect("scheduler");

    // Step 1: a cron automation and an on-demand one, both listed by GET schedules.
    let (status, timed) = client
        .post_json(
            routes::AUTOMATIONS,
            &draft("Every five", &root, Some("*/5 * * * *"), "Check the build bound."),
        )
        .await;
    assert_eq!(status, 200, "{timed}");
    let timed_id = timed["id"].as_str().expect("id").to_owned();
    let (status, manual) =
        client.post_json(routes::AUTOMATIONS, &draft("On demand", &root, None, "Hold slow.")).await;
    assert_eq!(status, 200, "{manual}");
    let manual_id = manual["id"].as_str().expect("id").to_owned();
    let (status, list) = get(&client, routes::SCHEDULES).await;
    assert_eq!(status, 200, "{list}");
    let rows = list["rows"].as_array().expect("rows");
    for id in [&timed_id, &manual_id] {
        assert!(
            rows.iter().any(|row| row["source"] == "automation" && row["id"] == id.as_str()),
            "{id} in {rows:?}"
        );
    }

    // Step 2: the injected clock reaches the first due time; tick fires the cron automation once.
    wall.set(at("2026-12-07T10:05:00Z"));
    let report = sched.tick().await;
    assert_eq!(report.runs.len(), 1, "only the cron automation is due");
    let mut outcomes = Vec::new();
    for task in report.runs {
        outcomes.push(task.handle.await.expect("join").expect("run outcome"));
    }
    assert_eq!(outcomes[0].state, RunState::Succeeded);
    // The run DTO has no session field (see the report); the session id is taken from the fire outcome.
    assert!(outcomes[0].session_id.is_some(), "the fake agent bound a session");
    let runs = wait_for_state(&client, &timed_id, RunState::Succeeded).await;
    assert_eq!(runs["items"].as_array().map(Vec::len), Some(1), "{runs}");

    // Step 2b (no double fire): see `replayed_fire_inserts_nothing`.
    replayed_fire_inserts_nothing(&server, &client, &sched, &timed_id).await;

    // Step 3: pause the cron automation, start the on-demand run (it stays open in the slow prompt), then crash.
    let (status, _) =
        client.post_json(&routes::AUTOMATION_PAUSE.replace("{id}", &timed_id), &json!({})).await;
    assert_eq!(status, 200, "pause");
    sched.run_now(&manual_id).await.expect("run now");
    wait_for_state(&client, &manual_id, RunState::Running).await;
    let starts_before_crash = mock.starts().snapshot().len();
    assert_eq!(starts_before_crash, 2, "one start for each fire so far");
    drop(sched);
    let data_dir = server.shutdown();

    // Restart on the same database; the injected clock is an hour past the lease the crashed run wrote.
    let restart_wall = ManualWall::at(Utc::now() + ChronoDuration::hours(1));
    let server = TestServer::start_with(options(&root, agents(), &restart_wall, &sink, Some(data_dir))).await;
    let client = Client::pair(&server).await;
    let sched = server.app.sched.clone().expect("scheduler");
    let report = sched.tick().await;
    // Opening the scheduler's store at restart already reconciled the crashed run to `interrupted`, so the
    // first tick's lease sweep finds nothing left to mark.
    assert_eq!(report.swept, 0, "{report:?}");
    assert!(report.runs.is_empty(), "the paused automation fires nothing");
    let runs = wait_for_state(&client, &manual_id, RunState::Interrupted).await;
    assert_eq!(runs["items"].as_array().map(Vec::len), Some(1), "{runs}");
    assert_eq!(
        mock.starts().snapshot().len(),
        starts_before_crash,
        "the restart calls the driver for nothing"
    );

    // Step 4: personal agent: create, update, hand off to a conversation, compact, read the timeline by seq.
    let (status, created) = client
        .post_json(
            routes::PERSONAL_CREATE,
            &json!({ "name": "Helper", "persona": "Calm.", "rules": "Be brief.", "brain": { "agentId": "mock", "profile": null } }),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    let agent_id = created["id"].as_str().expect("id").to_owned();
    let (status, updated) = put(
        &client,
        routes::PERSONAL,
        &json!({ "id": agent_id, "persona": "Warm.", "rules": "Be brief.\nAsk first.", "brain": { "agentId": "mock", "profile": "work" } }),
    )
    .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["brain"]["profile"], "work");
    let (status, hand) = client
        .post_json(
            routes::PERSONAL_HANDOFF,
            &json!({ "agentId": agent_id, "target": { "kind": "conversation", "cwd": root, "title": "Hand-off" } }),
        )
        .await;
    assert_eq!(status, 200, "{hand}");
    assert!(hand["sessionId"].as_str().is_some(), "{hand}");
    assert_eq!(hand["entry"]["kind"], "hand_off");
    let (status, compact) = client.post_json(routes::PERSONAL_COMPACT, &json!({ "agentId": agent_id })).await;
    assert_eq!(status, 200, "{compact}");
    assert_eq!(compact["kind"], "summary");
    let (status, timeline) = get(&client, &format!("{}?agent={agent_id}", routes::PERSONAL_TIMELINE)).await;
    assert_eq!(status, 200, "{timeline}");
    let entries = timeline["entries"].as_array().expect("entries");
    let seqs: Vec<i64> = entries.iter().map(|e| e["seq"].as_i64().expect("seq")).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "seq order: {seqs:?}");
    let kinds: Vec<&str> = entries.iter().filter_map(|e| e["kind"].as_str()).collect();
    assert!(kinds.contains(&"hand_off") && kinds.contains(&"summary"), "{kinds:?}");

    // Step 5: a subscription through the fake resolver, then one real turn that ends.
    let (status, sub) = client
        .post_json(
            routes::PUSH_SUBSCRIPTIONS,
            &json!({ "endpoint": ENDPOINT, "p256dh": "BNotAKeyJustAFixture", "auth": "c3VwZXI" }),
        )
        .await;
    assert_eq!(status, 201, "{sub}");
    let (status, session) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200, "{session}");
    let session_id = session["id"].as_str().expect("id").to_owned();
    let (status, _) =
        client.post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "hello" })).await;
    assert_eq!(status, 200);
    wait_for_sends(&sink, 1).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    let payloads = sink.payloads();
    assert_eq!(payloads.len(), 1, "exactly one send for one TurnEnd");
    let body: Value = serde_json::from_slice(&payloads[0]).expect("payload json");
    let mut keys: Vec<&str> = body.as_object().expect("object").keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["body", "session", "title"]);
    assert_eq!(body["session"], session_id.as_str());

    // The endpoint never reaches the logs. The positive control proves the capture sees this process's logs.
    tracing::info!(marker = "CS16-POSITIVE-CONTROL", "positive control");
    let logs = captured_logs();
    assert!(logs.contains("CS16-POSITIVE-CONTROL"), "the log capture is blind");
    assert!(!logs.contains(ENDPOINT), "the push endpoint appeared in a log line");

    // Step 6: the fake Prime heartbeat is listed with source prime and no source error.
    let (status, schedules) = get(&client, routes::SCHEDULES).await;
    assert_eq!(status, 200, "{schedules}");
    assert_eq!(schedules["errors"].as_array().map(Vec::len), Some(0), "{schedules}");
    let rows = schedules["rows"].as_array().expect("rows");
    assert!(rows.iter().any(|row| row["source"] == "prime"), "{rows:?}");

    fake.stop();
    drop(server);
}
