//! Acceptance tests of PI12: the poll loop of a forge on a simulated clock. The forge is a canned stub on 127.0.0.1
//! (plain http is allowed for loopback), the server clock is [`SimClock`], and no test waits on wall-clock time or
//! pauses tokio's clock over real sockets.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError};
use std::time::Duration;

use dirigent_forge::client::POLL_BUDGET_PER_HOUR;
use dirigent_forge::clock::Clock;
use dirigent_protocol::routes;
use dirigent_server::hub::{Envelope, Stamped};
use dirigent_types::{ForgeEvent, ForgeId, GlobalEvent};
use serde_json::json;
use support::forge_stub::{Canned, Stub};
use support::sim_clock::{SimClock, run_to, secs, wait_until};
use support::{Client, TestOptions, TestServer};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::TryRecvError;
use tracing_subscriber::fmt::MakeWriter;

/// Id of the forge every test adds.
const FORGE: &str = "gh";

/// Once-guard of the process-global log subscriber (test 8).
static INSTALL: Once = Once::new();
/// Every log line the process writes while the subscriber is installed (test 8).
static LOGS: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();

/// One GitHub issue, as the stub sends it. The title changes the body, so a changed title is a change of data.
fn issues_body(title: &str) -> String {
    json!([{
        "number": 1,
        "title": title,
        "state": "open",
        "user": { "login": "ada" },
        "updated_at": "2026-01-01T00:00:00Z",
        "html_url": "https://example.org/octo/repo/issues/1"
    }])
    .to_string()
}

/// A server, a client logged in, a stub forge and the simulated clock, with the forge added and its repository
/// watched. The first poll task has parked on its first wait when this returns.
struct Scene {
    server: TestServer,
    client: Client,
    sim: Arc<SimClock>,
    stub: Stub,
}

/// Starts a scene with a poll interval of `interval` seconds. `issues` is the answer script of the issues endpoint;
/// the pulls endpoint always answers an empty list.
async fn scene(interval: u64, issues: Vec<Canned>) -> Scene {
    scene_as(FORGE, interval, issues).await
}

/// Like [`scene`], with the forge id given.
async fn scene_as(forge: &str, interval: u64, issues: Vec<Canned>) -> Scene {
    let stub = Stub::start(vec![("issues", issues), ("pulls", vec![Canned::new(200, &[], "[]")])]).await;
    let sim = SimClock::new();
    let server = TestServer::start_with(TestOptions {
        settings: Some(json!({ "forge": { "poll_interval_secs": interval } })),
        ..TestOptions::default()
    })
    .await;
    let clock: Arc<dyn Clock> = sim.clone();
    server.app.forge.set_clock(clock);
    let client = Client::pair(&server).await;
    let cfg = json!({
        "id": forge,
        "kind": "git_hub",
        "base_url": format!("http://{}/", stub.addr()),
        "allow_private_hosts": [],
        "allow_insecure_loopback": true,
        "max_pages": 1,
        "has_token": false
    });
    let (status, body) = client.post_json(routes::FORGE_ADD, &json!({ "forge": cfg })).await;
    assert_eq!(status, 200, "adding the forge must succeed: {body}");
    server.app.forge.watch_repo(&ForgeId::parse(forge).unwrap(), "octo", "repo");
    wait_until("the poll task to park on its first wait", || sim.pending_count() >= 1).await;
    Scene { server, client, sim, stub }
}

/// Every event received so far on a subscription, drained.
fn drain(events: &mut Receiver<Stamped>) -> Vec<Envelope> {
    let mut out = Vec::new();
    loop {
        match events.try_recv() {
            Ok((_, envelope)) => out.push(envelope),
            Err(TryRecvError::Lagged(_)) => {}
            Err(TryRecvError::Empty | TryRecvError::Closed) => return out,
        }
    }
}

/// Number of `Updated` forge events among the events received so far; drains the subscription.
fn updates(events: &mut Receiver<Stamped>) -> usize {
    drain(events)
        .iter()
        .filter(|e| matches!(e, Envelope::Global(GlobalEvent::Forge(ForgeEvent::Updated { .. }))))
        .count()
}

/// The heads of the requests that went to the issues endpoint, in order.
fn issue_heads(stub: &Stub) -> Vec<String> {
    stub.heads().into_iter().filter(|h| h.starts_with("GET /repos/octo/repo/issues")).collect()
}

/// Test 1: the interval is 60 s; over 180 simulated seconds the stub sees three polls per endpoint.
#[tokio::test]
async fn t1_interval_of_60_seconds_gives_three_polls_in_180_seconds() {
    let s = scene(60, vec![Canned::new(200, &[], &issues_body("a"))]).await;
    run_to(&s.sim, secs(180)).await;
    wait_until("three issues polls", || s.stub.count_for("issues") == 3).await;
    run_to(&s.sim, secs(200)).await;
    assert_eq!(s.stub.count_for("issues"), 3, "ticks are due at 60, 120 and 180 only");
    assert_eq!(s.stub.count_for("pulls"), 3, "the pulls endpoint is polled on each tick too");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 2: the second poll sends the stored `ETag` as `If-None-Match`; a `304` is no change and emits no event.
#[tokio::test]
async fn t2_304_sends_if_none_match_and_emits_no_event() {
    let s = scene(
        60,
        vec![
            Canned::new(200, &[("ETag", "\"e1\"")], &issues_body("a")),
            Canned::new(304, &[("ETag", "\"e1\"")], ""),
        ],
    )
    .await;
    let mut events = s.server.hub.subscribe(None).live;
    run_to(&s.sim, secs(60)).await;
    run_to(&s.sim, secs(120)).await;
    wait_until("the second issues poll", || s.stub.count_for("issues") == 2).await;
    let heads = issue_heads(&s.stub);
    assert!(
        heads[1].to_ascii_lowercase().contains("if-none-match: \"e1\""),
        "the second poll must send the stored ETag: {}",
        heads[1]
    );
    assert_eq!(updates(&mut events), 0, "neither the first answer (baseline) nor the 304 is a change");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 3: a 429 with `Retry-After: 120` pauses the poll; no request goes out during the pause. With a huge
/// `Retry-After` the pause is capped at one hour.
#[tokio::test]
async fn t3_429_pauses_for_retry_after_and_caps_it() {
    let s = scene(
        60,
        vec![Canned::new(429, &[("Retry-After", "120")], ""), Canned::new(200, &[], &issues_body("a"))],
    )
    .await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the rate-limited poll", || s.stub.count_for("issues") == 1).await;
    run_to(&s.sim, secs(239)).await;
    assert_eq!(s.stub.request_count(), 1, "no request during the 120 s pause (and the interval after it)");
    run_to(&s.sim, secs(240)).await;
    wait_until("the poll after the pause", || s.stub.count_for("issues") == 2).await;
    s.server.app.forge.stop_all_polls().await;

    let capped = scene(60, vec![Canned::new(429, &[("Retry-After", "99999")], "")]).await;
    run_to(&capped.sim, secs(60)).await;
    wait_until("the rate-limited poll", || capped.stub.count_for("issues") == 1).await;
    run_to(&capped.sim, secs(3719)).await;
    assert_eq!(capped.stub.request_count(), 1, "a Retry-After beyond the cap waits at most 3600 s");
    run_to(&capped.sim, secs(3720)).await;
    wait_until("the poll after the capped pause", || capped.stub.count_for("issues") == 2).await;
    capped.server.app.forge.stop_all_polls().await;
}

/// Test 4: removing a forge stops its poll task; after the removal the stub sees no further request, even when a
/// long time passes.
#[tokio::test]
async fn t4_removed_forge_gets_no_request_after_removal() {
    let s = scene(60, vec![Canned::new(200, &[], &issues_body("a"))]).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the first poll", || s.stub.count_for("issues") == 1).await;
    let (status, body) = s.client.post_json(routes::FORGE_REMOVE, &json!({ "id": FORGE })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(s.server.app.forge.poll_count(), 0, "the poll task is no longer registered");
    assert_eq!(s.sim.pending_count(), 0, "the poll task's sleep is gone with the task");
    let after_removal = s.stub.request_count();
    run_to(&s.sim, secs(360)).await;
    run_to(&s.sim, secs(3600)).await;
    assert_eq!(s.stub.request_count(), after_removal, "no request may go out after the removal");
}

/// Test 5: only changed data is an event. The baseline answer and a repeated answer emit nothing; each change emits
/// one `Updated`.
#[tokio::test]
async fn t5_only_changes_become_forge_events() {
    let s = scene(
        60,
        vec![
            Canned::new(200, &[], &issues_body("a")),
            Canned::new(200, &[], &issues_body("a")),
            Canned::new(200, &[], &issues_body("b")),
            Canned::new(200, &[], &issues_body("b")),
        ],
    )
    .await;
    let mut events = s.server.hub.subscribe(None).live;
    run_to(&s.sim, secs(240)).await;
    assert_eq!(s.stub.count_for("issues"), 4, "four ticks ran");
    assert_eq!(updates(&mut events), 1, "exactly one change (a to b) emits one Updated event");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 6: the poll budget is never exceeded, and a user request is not starved by it.
///
/// The hourly poll budget caps the poll requests of one forge in any hour at `POLL_BUDGET_PER_HOUR`. Once the budget
/// is spent, a user request (which takes the user bucket, not the poll budget) still completes at once.
#[tokio::test]
async fn t6_poll_budget_is_never_exceeded_and_user_requests_are_not_starved() {
    let s = scene(60, vec![Canned::new(200, &[], &issues_body("a"))]).await;
    run_to(&s.sim, secs(3600)).await;
    let polls = s.stub.request_count();
    let budget = usize::try_from(POLL_BUDGET_PER_HOUR).expect("budget fits in usize");
    assert!(polls <= budget, "{polls} poll requests in one hour, budget {POLL_BUDGET_PER_HOUR}");
    assert!(polls > 0, "polls must go out at all");

    let now = s.sim.now();
    let user = tokio::time::timeout(
        Duration::from_secs(10),
        s.client.post_json(routes::FORGE_ISSUES, &json!({ "forge": FORGE, "owner": "octo", "repo": "repo" })),
    )
    .await
    .expect("a user request must not wait on the poll budget");
    assert_eq!(user.0, 200, "the user request must succeed: {}", user.1);
    assert_eq!(s.sim.now(), now, "the user request completed without any simulated time passing");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 7: stopping a poll task waits until the task has ended; afterwards no poll task is parked on the clock and no
/// request goes out, however long time runs.
#[tokio::test]
async fn t7_stop_is_awaited_and_no_poll_task_survives() {
    let s = scene(60, vec![Canned::new(200, &[], &issues_body("a"))]).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the first poll", || s.stub.count_for("issues") == 1).await;
    s.server.app.forge.stop_all_polls().await;
    assert_eq!(s.server.app.forge.poll_count(), 0, "no poll handle is registered after the stop");
    assert_eq!(s.sim.pending_count(), 0, "no poll task is parked on the clock after the stop");
    let after_stop = s.stub.request_count();
    run_to(&s.sim, secs(7200)).await;
    assert_eq!(s.stub.request_count(), after_stop, "no request after the stop");
}

/// Installs the process-global JSON subscriber once. The server logs from its own threads, so only a global
/// subscriber sees its rows; a second install in this process is ignored.
fn capture_logs() {
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(LogMaker)
            .with_max_level(tracing::Level::INFO)
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

/// Everything captured so far, as text.
fn captured() -> String {
    let raw =
        LOGS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap_or_else(PoisonError::into_inner).clone();
    String::from_utf8_lossy(&raw).into_owned()
}

/// Writer that appends every log line to [`LOGS`].
struct LogSink;

impl std::io::Write for LogSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOGS.get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Hands out [`LogSink`] writers to the subscriber.
struct LogMaker;

impl<'a> MakeWriter<'a> for LogMaker {
    type Writer = LogSink;

    fn make_writer(&'a self) -> LogSink {
        LogSink
    }
}

/// Test 8: the token never reaches an event or a log line; a positive control proves the capture sees the poll task's
/// own log rows, and the token did go out on the wire.
#[tokio::test]
async fn t8_token_never_reaches_events_or_logs() {
    capture_logs();
    // Built at run time from a fixed prefix, so the file holds no key-shaped literal.
    let token = format!("{}{}", "poll-token-", "0042");
    let s = scene_as("tokgh", 60, vec![Canned::new(401, &[], "{\"message\":\"bad credentials\"}")]).await;
    let (status, body) =
        s.client.post_json(routes::FORGE_TOKEN_SET, &json!({ "id": "tokgh", "token": token })).await;
    assert_eq!(status, 200, "{body}");
    let mut events = s.server.hub.subscribe(None).live;

    run_to(&s.sim, secs(60)).await;
    wait_until("the rejected poll to be logged", || captured().contains("poll failed")).await;
    s.server.app.forge.stop_all_polls().await;

    // Positive control: the capture sees the poll task's own row for this forge.
    let logs = captured();
    assert!(
        logs.lines().any(|line| line.contains("forge answered") && line.contains("tokgh")),
        "the capture must see the poll task's log rows"
    );
    // The token went out on the wire (the stub recorded the Authorization header).
    let heads = s.stub.heads();
    assert!(heads.iter().any(|h| h.contains(&token)), "the poll must send the token to the forge");
    // Nothing the server logged or published carries the token.
    assert!(!logs.contains(&token), "no log line may carry the token");
    let published = format!("{:?}", drain(&mut events));
    assert!(!published.contains(&token), "no event may carry the token");
    assert!(
        !published.contains("Updated"),
        "a failed poll publishes no Updated event (the positive control is the log rows above)"
    );
}
