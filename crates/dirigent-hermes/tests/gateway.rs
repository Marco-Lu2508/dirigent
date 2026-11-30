//! HM-H2 acceptance tests, part 1: the WebSocket client against the fake gateway (`dirigent-fake-hermes`) and, where
//! the fake cannot misbehave on demand, against a scripted stub on 127.0.0.1. Part 2 is `gateway/http.rs`, part 3
//! `gateway/instance.rs`, the typed bodies are in `gateway/bodies.rs`. Nothing here touches a real Hermes.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::missing_panics_doc)]

// The parts live in `tests/gateway/`; a test crate root looks for its modules next to itself, hence the paths.
#[path = "gateway/bodies.rs"]
mod bodies;
#[path = "gateway/fake.rs"]
mod fake;
#[path = "gateway/fixtures.rs"]
mod fixtures;
#[path = "gateway/http.rs"]
mod http;
#[path = "gateway/instance.rs"]
mod instance;
#[path = "gateway/stub.rs"]
mod stub;
#[path = "support/mod.rs"]
mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_hermes::gateway::{ProfileList, RuntimeDescription};
use dirigent_hermes::{GatewayClient, GatewayOptions, HermesError, RpcError};
use fake::FakeHome;
use serde_json::{Value, json};
use stub::{Mode, Spec, Stub};

/// The subprotocols a client offers: the protocol and a ticket.
#[must_use]
pub fn protocols(ticket: &str) -> Vec<String> {
    vec!["hermes-gateway-v1".into(), format!("hermes-gateway-ticket.{ticket}")]
}

/// Short limits that keep failing tests short.
#[must_use]
pub fn quick() -> GatewayOptions {
    GatewayOptions {
        request_timeout: Duration::from_secs(5),
        ping_interval: Duration::from_secs(60),
        connect_timeout: Duration::from_secs(5),
        ready_timeout: Duration::from_millis(300),
    }
}

/// Polls `check` every 20 ms for up to 5 s.
pub async fn wait_until(mut check: impl FnMut() -> bool) {
    for _ in 0..250 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition not met within 5 s");
}

/// 1a: a gateway that does not echo exactly `hermes-gateway-v1` is refused, whatever it echoes instead.
#[tokio::test]
async fn a_wrong_echoed_subprotocol_fails_connect() {
    let ticket = "ticket-for-test-1a";
    for echo in [Some(format!("hermes-gateway-ticket.{ticket}")), Some("other-protocol".to_owned()), None] {
        let stub = Stub::start(Spec { echo: echo.clone(), ..Spec::new(Mode::Echo) }).await;
        let error = GatewayClient::connect(&stub.url, &protocols(ticket)).await.expect_err("must be refused");
        let text = format!("{error} {error:?}");
        assert!(matches!(error, HermesError::Protocol(_)), "echo {echo:?}: {text}");
        assert!(text.contains("hermes-gateway-v1"), "echo {echo:?}: {text}");
        assert!(!text.contains(ticket), "the error repeats the ticket: {text}");
    }
}

/// 1b: no `gateway.ready` within the limit fails `connect`; a refused upgrade is a ticket or protocol error.
#[tokio::test]
async fn a_missing_gateway_ready_times_out() {
    let silent = Stub::start(Spec { ready: false, ..Spec::new(Mode::Echo) }).await;
    let started = Instant::now();
    let error =
        GatewayClient::connect_with(&silent.url, &protocols("t"), quick()).await.expect_err("no ready");
    assert!(matches!(&error, HermesError::Protocol(text) if text.contains("gateway.ready")), "{error:?}");
    assert!(started.elapsed() >= Duration::from_millis(300), "gave up after {:?}", started.elapsed());

    for (status, ticket_error) in [(401_u16, true), (403, true), (500, false)] {
        let refusing = Stub::start(Spec { refuse: Some(status), ..Spec::new(Mode::Echo) }).await;
        let error =
            GatewayClient::connect_with(&refusing.url, &protocols("t"), quick()).await.expect_err("refused");
        assert_eq!(matches!(error, HermesError::Ticket(_)), ticket_error, "HTTP {status}: {error:?}");
    }
}

/// 2a: ten concurrent calls get their own results, even when the gateway answers in reverse order.
#[tokio::test]
async fn ten_concurrent_calls_get_their_own_results() {
    let stub = Stub::start(Spec::new(Mode::Reverse(10))).await;
    let client = Arc::new(GatewayClient::connect(&stub.url, &protocols("t")).await.expect("connect"));
    let calls: Vec<_> = (0..10_u64)
        .map(|n| {
            let client = client.clone();
            tokio::spawn(async move { client.call::<_, Value>("echo.test", json!({"n": n})).await })
        })
        .collect();
    for (n, call) in calls.into_iter().enumerate() {
        let result = call.await.expect("task").expect("call");
        assert_eq!(result["params"]["n"], json!(n), "call {n} received {result}");
    }
}

/// 2b: concurrent calls of different methods against the fake gateway decode to their own typed results.
#[tokio::test]
async fn concurrent_calls_against_the_fake_decode_their_own_types() {
    let home = FakeHome::new();
    let (url, ticket) = home.start_gateway().await;
    std::fs::create_dir_all(home.path().join("profiles/coder")).expect("profile dir");
    let client = Arc::new(GatewayClient::connect(&url, &protocols(&ticket)).await.expect("connect"));
    let (mut profiles, mut runtimes) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        let (a, b) = (client.clone(), client.clone());
        profiles
            .push(tokio::spawn(async move { a.call::<_, ProfileList>("profiles.list", json!({})).await }));
        runtimes
            .push(tokio::spawn(async move { b.call::<_, RuntimeDescription>("runtime.describe", ()).await }));
    }
    for call in profiles {
        let page = call.await.expect("task").expect("profiles");
        let names: Vec<String> = page.profiles.into_iter().map(|profile| profile.name).collect();
        assert_eq!(names, ["default", "coder"]);
    }
    for call in runtimes {
        assert!(call.await.expect("task").expect("runtime").has_capability("session-transcript-v1"));
    }
}

/// 2c (paused time): a call nobody answers fails with `Timeout` after exactly the 30 s request limit.
#[tokio::test]
async fn a_stalled_call_times_out_after_thirty_seconds() {
    let stub = Stub::start(Spec::new(Mode::Silent)).await;
    let client = GatewayClient::connect(&stub.url, &protocols("t")).await.expect("connect");
    assert_eq!(GatewayOptions::default().request_timeout, Duration::from_secs(30));
    tokio::time::pause();
    let started = tokio::time::Instant::now();
    let error = client.call::<_, Value>("session.list", json!({})).await.expect_err("stalled");
    assert!(matches!(error, RpcError::Timeout), "{error:?}");
    let waited = started.elapsed();
    assert!(waited >= Duration::from_secs(30) && waited < Duration::from_secs(31), "waited {waited:?}");
}

/// 2d: pings go out at the configured interval, an answered ping keeps the connection, and a connection whose
/// pings draw no frame at all ends, failing waiting calls with `Closed`. The default interval is 20 s.
#[tokio::test]
async fn keep_alive_pings_are_sent_and_an_unanswered_one_ends_the_connection() {
    assert_eq!(GatewayOptions::default().ping_interval, Duration::from_secs(20));
    let options = GatewayOptions { ping_interval: Duration::from_millis(100), ..quick() };
    let healthy = Stub::start(Spec::new(Mode::Echo)).await;
    let client =
        GatewayClient::connect_with(&healthy.url, &protocols("t"), options.clone()).await.expect("connect");
    wait_until(|| healthy.seen.lock().expect("seen").count("gateway.ping") >= 3).await;
    assert!(!client.is_closed(), "answered pings must keep the connection open");

    let silent = Stub::start(Spec::new(Mode::Silent)).await;
    let client = GatewayClient::connect_with(&silent.url, &protocols("t"), options).await.expect("connect");
    let result = client.call::<_, Value>("session.list", json!({})).await;
    assert!(matches!(result, Err(RpcError::Closed)), "{result:?}");
    assert!(client.is_closed());
}

/// 3: a call with an unknown parameter key is `OutOfSync`; other gateway errors keep their code and text.
#[tokio::test]
async fn an_unknown_parameter_key_is_out_of_sync() {
    let home = FakeHome::new();
    let (url, ticket) = home.start_gateway().await;
    let client = GatewayClient::connect(&url, &protocols(&ticket)).await.expect("connect");
    let error = client
        .call::<_, Value>("session.list", json!({"scope": "stored", "bogus": 1}))
        .await
        .expect_err("4001");
    assert!(matches!(&error, RpcError::OutOfSync { method } if method == "session.list"), "{error:?}");
    client.call::<_, Value>("session.list", json!({"scope": "stored"})).await.expect("known keys answer");
    let error = client.call::<_, Value>("no.such.method", ()).await.expect_err("unknown method");
    assert!(
        matches!(&error, RpcError::Refused { code: -32601, message } if message == "unknown method"),
        "{error:?}"
    );
}

/// 3b: the codes 4000 and 4001 are `OutOfSync`; any other code is `Refused` with Hermes' own text.
#[tokio::test]
async fn error_codes_4000_and_4001_are_out_of_sync_and_others_are_refused() {
    for (code, out_of_sync) in [(4000_i64, true), (4001, true), (4002, false), (-32602, false), (5000, false)]
    {
        let stub = Stub::start(Spec::new(Mode::Fail(code))).await;
        let client = GatewayClient::connect(&stub.url, &protocols("t")).await.expect("connect");
        let error = client.call::<_, Value>("prompt.submit", json!({})).await.expect_err("an error answer");
        match error {
            RpcError::OutOfSync { method } => {
                assert!(out_of_sync && method == "prompt.submit", "code {code}");
            }
            RpcError::Refused { code: got, message } => {
                assert!(
                    !out_of_sync && got == code && message == "stub failure",
                    "code {code}: {got} {message}"
                );
            }
            other => panic!("code {code}: {other:?}"),
        }
    }
}

/// 4a: a connection that ends fails what is pending with `Closed`; the next `rpc()` reconnects with a new ticket
/// (the fake refuses reused tickets, so a reused one would fail the connect).
#[tokio::test]
async fn a_dropped_socket_fails_pending_calls_and_the_next_call_reconnects() {
    let home = FakeHome::new();
    home.start_gateway().await;
    let proxy = fake::CutProxy::start(home.gateway_port()).await;
    home.route_through(proxy.port);
    let instance = dirigent_hermes::HermesInstance::new(home.config());
    let first = instance.rpc().await.expect("first connection");
    first.call::<_, Value>("gateway.ping", ()).await.expect("ping through the proxy");
    let mut events = first.events();
    let attaches = home.attach_calls().len();

    proxy.hold();
    let calls: Vec<_> = (0..3)
        .map(|_| {
            let client = first.clone();
            tokio::spawn(async move { client.call::<_, Value>("profiles.list", json!({})).await })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(100)).await;
    proxy.cut();
    for call in calls {
        let result = call.await.expect("task");
        assert!(matches!(result, Err(RpcError::Closed)), "{result:?}");
    }
    let ended = events.recv().await;
    assert!(matches!(ended, Err(tokio::sync::broadcast::error::RecvError::Closed)), "{ended:?}");
    wait_until(|| first.is_closed()).await;

    let second = instance.rpc().await.expect("reconnect");
    assert!(!Arc::ptr_eq(&first, &second));
    let profiles: ProfileList = second.call("profiles.list", json!({})).await.expect("call after reconnect");
    assert_eq!(profiles.profiles[0].name, "default");
    assert_eq!(home.attach_calls().len(), attaches, "a lost socket reconnects through the known endpoint");
}

/// Events reach subscribers, junk frames are skipped, a request from the gateway is refused with -32601, and the
/// event stream ends when the gateway goes away.
#[tokio::test]
async fn events_reach_subscribers_and_server_requests_are_refused() {
    let event = json!({"jsonrpc": "2.0", "method": "event", "params": {"type": "subagent.start", "session_id": "s1",
        "seq": 4, "replay_epoch": "e1", "payload": {"subagent_id": "sa-1"}}});
    let request = json!({"jsonrpc": "2.0", "id": "srv-1", "method": "clarify.ask", "params": {}});
    let spec = Spec {
        push: vec!["{not json".into(), event.to_string(), request.to_string()],
        ..Spec::new(Mode::DropOnRequest)
    };
    let stub = Stub::start(spec).await;
    let client = GatewayClient::connect(&stub.url, &protocols("t")).await.expect("connect");
    assert_eq!(client.ready_event().replay_epoch.as_deref(), Some("e1"));
    let mut events = client.events();
    let received =
        tokio::time::timeout(Duration::from_secs(5), events.recv()).await.expect("in time").expect("event");
    assert_eq!(
        (received.kind.as_str(), received.session_id.as_deref(), received.seq),
        ("subagent.start", Some("s1"), Some(4))
    );
    assert_eq!(received.payload["subagent_id"], json!("sa-1"));
    wait_until(|| stub.seen.lock().expect("seen").frames.iter().any(|f| f["error"]["code"] == json!(-32601)))
        .await;
    let _ = client.call::<_, Value>("anything", ()).await;
    let ended = events.recv().await;
    assert!(matches!(ended, Err(tokio::sync::broadcast::error::RecvError::Closed)), "{ended:?}");
}
