//! Acceptance 7 and the rest of `HermesInstance`: one `attach --start` for an absent gateway, reuse, backoff, a
//! restarted gateway, the HTTP client attaching again, and tickets that never reach logs or error messages.

use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dirigent_hermes::gateway::RuntimeDescription;
use dirigent_hermes::{GatewayClient, HermesError, HermesInstance, NativeHttp, ReconnectPolicy};
use serde_json::{Value, json};

use crate::fake::FakeHome;
use crate::http::Tickets;
use crate::stub::{HttpStub, Mode, Spec, Stub};
use crate::{protocols, quick, wait_until};

/// 7: an instance runs nothing until it is used; an absent gateway is started by one `attach --start`, and the
/// connection, the HTTP client and later calls all reuse that endpoint.
#[tokio::test]
async fn an_absent_gateway_is_started_by_one_attach_start() {
    let home = FakeHome::new();
    let instance = HermesInstance::new(home.config());
    assert!(home.attach_calls().is_empty(), "creating an instance must run nothing");
    let client = instance.rpc().await.expect("rpc starts the gateway");
    let described: RuntimeDescription = client.call("runtime.describe", json!({})).await.expect("describe");
    assert!(described.has_capability("acp-editor-policy-v1"));
    assert_eq!(home.attach_calls(), ["gateway attach --json --start"]);

    assert!(Arc::ptr_eq(&client, &instance.rpc().await.expect("again")), "a live connection is reused");
    let skills: Value =
        instance.http().await.expect("http").get("/api/skills", "default").await.expect("get");
    assert_eq!(skills, json!({"skills": []}));
    assert_eq!(home.attach_calls().len(), 1, "no further attach for a known endpoint");
}

/// The wait after failures: 1 s, 2 s, 4 s ... capped at 30 s.
#[test]
fn reconnect_delays_double_from_one_second_up_to_thirty() {
    let policy = ReconnectPolicy::default();
    let delays: Vec<u64> = (1..=8).map(|failures| policy.delay(failures).as_secs()).collect();
    assert_eq!(delays, [1, 2, 4, 8, 16, 30, 30, 30]);
    assert_eq!((policy.delay(0).as_secs(), policy.delay(u32::MAX).as_secs()), (1, 30));
}

/// A gateway that stays absent: each attempt runs `attach --start` twice (exit 5 is repeated once), and further
/// attempts inside the wait fail at once without running Hermes again.
#[tokio::test]
async fn a_gateway_that_stays_absent_is_attempted_twice_per_try_and_then_backed_off() {
    let home = FakeHome::absent();
    let policy = ReconnectPolicy { initial: Duration::from_millis(1500), max: Duration::from_secs(3) };
    let instance = HermesInstance::with_options(home.config(), policy, quick());
    let calls = || home.attach_calls().len();

    let error = instance.rpc().await.expect_err("absent");
    let started = matches!(&error, HermesError::Verdict { exit_code: 5, message, .. } if message == "Hermes gateway did not start");
    assert!(started, "{error:?}");
    assert_eq!(calls(), 2);
    let gated = instance.rpc().await.expect_err("inside the wait");
    assert!(
        matches!(&gated, HermesError::Io(io) if io.kind() == std::io::ErrorKind::NotConnected),
        "{gated:?}"
    );
    let gated = instance.http().await.expect_err("inside the wait");
    assert!(
        matches!(&gated, HermesError::Io(io) if io.kind() == std::io::ErrorKind::NotConnected),
        "{gated:?}"
    );
    assert_eq!(calls(), 2, "no attach while waiting");
    tokio::time::sleep(Duration::from_millis(1600)).await;
    instance.rpc().await.expect_err("still absent");
    assert_eq!(calls(), 4, "the next attempt runs after the wait");
}

/// 4b: a gateway that exited is found again: the known endpoint fails, `attach --start` starts a new gateway.
#[tokio::test]
async fn a_restarted_gateway_is_found_again_through_attach() {
    let home = FakeHome::new();
    let instance = HermesInstance::new(home.config());
    let first = instance.rpc().await.expect("first connection");
    home.kill_gateway();
    wait_until(|| first.is_closed()).await;
    let second = instance.rpc().await.expect("reconnect through a new gateway");
    second.call::<_, RuntimeDescription>("runtime.describe", ()).await.expect("works again");
    assert_eq!(home.attach_calls().len(), 2, "one attach for the start, one after the exit");
}

/// Repeats a request until it fails: the gateway is gone. Without one, no ticket can be minted (the fake's ticket
/// server loses its gateway) or no connection is made.
async fn until_it_fails(http: &NativeHttp) -> HermesError {
    for _ in 0..250 {
        match http.get::<Value>("/api/skills", "default").await {
            Ok(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            Err(error) => return error,
        }
    }
    panic!("the gateway did not go away");
}

/// The HTTP client of an instance whose gateway exited attaches again on the next `http()`, but not more often than
/// once per backoff step, so a gateway that stays broken cannot cause a storm of attach calls.
#[tokio::test]
async fn the_http_client_attaches_again_after_the_gateway_exits() {
    let home = FakeHome::new();
    let policy = ReconnectPolicy { initial: Duration::from_secs(2), max: Duration::from_secs(4) };
    let instance = HermesInstance::with_options(home.config(), policy, quick());
    let http = instance.http().await.expect("http");
    http.get::<Value>("/api/skills", "default").await.expect("get");
    home.kill_gateway();
    let error = until_it_fails(&http).await;
    assert!(matches!(&error, HermesError::Io(_) | HermesError::Ticket(_)), "{error:?}");
    let again = instance.http().await.expect("attach again");
    again.get::<Value>("/api/skills", "default").await.expect("works again");
    assert_eq!(home.attach_calls().len(), 2);

    home.kill_gateway();
    until_it_fails(&again).await;
    instance.http().await.expect("the stale client is handed out again");
    assert_eq!(home.attach_calls().len(), 2, "no second repair within one backoff step");
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let repaired = instance.http().await.expect("attach again after the step");
    repaired.get::<Value>("/api/skills", "default").await.expect("works again");
    assert_eq!(home.attach_calls().len(), 3);
}

#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("buffer").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Everything any crate logs through `tracing` in this test binary, at every level.
fn captured_logs() -> Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let buffer = Buffer(Arc::default());
        let sink = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
        buffer.0
    })
    .clone()
}

/// Tickets never appear in logs or error messages: failing and succeeding connections, HTTP requests and instance
/// attempts run with known ticket values, and neither the log nor any error or `Debug` text contains one.
#[tokio::test]
async fn tickets_never_appear_in_logs_or_error_messages() {
    let logs = captured_logs();
    tracing::info!("log capture canary");
    let secret = "secret-ticket-value-4f9c";
    let mut texts = Vec::new();
    let mut note = |text: String| texts.push(text);

    let stub =
        Stub::start(Spec { echo: Some(format!("hermes-gateway-ticket.{secret}")), ..Spec::new(Mode::Echo) })
            .await;
    let error = GatewayClient::connect(&stub.url, &protocols(secret)).await.expect_err("wrong echo");
    note(format!("{error} {error:?}"));
    let refusing = Stub::start(Spec { refuse: Some(401), ..Spec::new(Mode::Echo) }).await;
    let error = GatewayClient::connect(&refusing.url, &protocols(secret)).await.expect_err("refused");
    note(format!("{error} {error:?}"));
    let stub = Stub::start(Spec::new(Mode::Echo)).await;
    let client = GatewayClient::connect_with(&stub.url, &protocols(secret), quick()).await.expect("connect");
    client.call::<_, Value>("session.list", json!({})).await.expect("call");
    note(format!("{client:?}"));

    let http_stub = HttpStub::start(vec![(401, r#"{"detail": "nope"}"#.to_owned())]).await;
    let http = NativeHttp::new(&http_stub.base, Tickets::synthetic()).expect("client");
    let error = http.get::<Value>("/api/skills", "default").await.expect_err("refused twice");
    note(format!("{error} {error:?} {http:?}"));

    let home = FakeHome::new();
    let instance = HermesInstance::new(home.config());
    let live = instance.rpc().await.expect("instance connects");
    instance.http().await.expect("instance http").get::<Value>("/api/skills", "default").await.expect("get");
    home.kill_gateway();
    wait_until(|| live.is_closed()).await;
    instance.rpc().await.expect("the instance attaches again");
    note(format!("{instance:?}"));
    let absent = FakeHome::absent();
    let failing = HermesInstance::new(absent.config());
    let error = failing.rpc().await.expect_err("absent");
    note(format!("{error} {error:?}"));

    let log = String::from_utf8_lossy(&logs.lock().expect("logs")).into_owned();
    assert!(log.contains("log capture canary"), "the capture does not work");
    assert!(log.contains("gateway connection ready"), "the crate's own log lines are not captured:\n{log}");
    let forbidden = [secret, "synthetic-ticket", "tkt-", "hermes-gateway-ticket"];
    for needle in forbidden {
        assert!(!log.contains(needle), "the log contains `{needle}`:\n{log}");
        for text in &texts {
            assert!(!text.contains(needle), "an error or Debug text contains `{needle}`: {text}");
        }
    }
}
