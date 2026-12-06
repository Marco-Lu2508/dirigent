//! Acceptance tests of the CDP client (P4 PB1). Loopback only, no Chromium, no network.
#![cfg(feature = "testkit")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::time::Duration;

use dirigent_browser::cdp::CdpClient;
use dirigent_browser::cdp::frames::parse_frame;
use dirigent_browser::cdp::session::SessionHandle;
use dirigent_browser::error::BrowserError;
use dirigent_browser::testkit::{FakeCdp, Reply};
use futures::future::join_all;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

type Ws = WebSocketStream<TcpStream>;

/// Upper bound on any wait in these tests, so a hang fails instead of blocking the run.
const WAIT: Duration = Duration::from_secs(5);

/// A raw loopback listener: the test controls every frame the "browser" sends.
async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    (listener, url)
}

async fn accept(listener: &TcpListener) -> Ws {
    let (stream, _) = listener.accept().await.unwrap();
    tokio_tungstenite::accept_async(stream).await.unwrap()
}

/// Reads the next text frame from the client as JSON.
async fn read_request(ws: &mut Ws) -> Value {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(text.as_str()).unwrap(),
            Some(Ok(_)) => {}
            other => panic!("expected a request frame, got {other:?}"),
        }
    }
}

async fn send_frame(ws: &mut Ws, value: Value) {
    ws.send(Message::text(value.to_string())).await.unwrap();
}

#[allow(clippy::needless_pass_by_value)] // `Handler` takes the params by value
fn version(_params: Value) -> Reply {
    Reply::Result(json!({"product": "Chrome/0"}))
}

#[allow(clippy::needless_pass_by_value)] // `Handler` takes the params by value
fn silent(_params: Value) -> Reply {
    Reply::Silent
}

// Test 1: a scripted response comes back, and an event pushed by the fake reaches subscribers.
#[tokio::test]
async fn scripted_result_and_pushed_event_arrive() {
    let fake = FakeCdp::start();
    fake.script("Target.getVersion", version);
    let client = CdpClient::connect_with_timeout(&fake.url(), WAIT).await.unwrap();
    let mut events = client.subscribe();
    let v = client.send("Target.getVersion", json!({}), None).await.unwrap();
    assert_eq!(v["product"], "Chrome/0");
    fake.emit(json!({"method": "Target.targetCreated", "params": {"n": 1}}));
    let ev = tokio::time::timeout(WAIT, events.recv()).await.expect("event in time").expect("channel open");
    assert_eq!(ev.method, "Target.targetCreated");
    assert_eq!(ev.params["n"], 1);
}

// Test 2: 500 concurrent sends, answered in reverse order; each caller gets its own result.
#[tokio::test]
async fn five_hundred_concurrent_sends_get_their_own_result() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        let mut requests = Vec::new();
        for _ in 0..500 {
            requests.push(read_request(&mut ws).await);
        }
        for req in requests.iter().rev() {
            send_frame(&mut ws, json!({"id": req["id"], "result": {"n": req["params"]["n"]}})).await;
        }
        while ws.next().await.is_some() {}
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    let calls = (0..500u64).map(|n| {
        let c = client.clone();
        async move { (n, c.send("Test.echo", json!({"n": n}), None).await) }
    });
    for (n, result) in join_all(calls).await {
        assert_eq!(result.unwrap()["n"], n);
    }
    drop(client);
    server.abort();
}

// Test 3: a response with an unknown id is dropped and the connection stays usable.
#[tokio::test]
async fn unknown_id_is_dropped_connection_stays_usable() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        for _ in 0..2 {
            let req = read_request(&mut ws).await;
            send_frame(&mut ws, json!({"id": 424_242, "result": {}})).await;
            send_frame(&mut ws, json!({"id": req["id"], "result": {"ok": true}})).await;
        }
        while ws.next().await.is_some() {}
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    for _ in 0..2 {
        let v = client.send("Test.ping", json!({}), None).await.unwrap();
        assert_eq!(v["ok"], true);
    }
    server.abort();
}

// Test 4: a request that never gets an answer times out after the configured duration.
#[tokio::test]
async fn silent_request_times_out() {
    let fake = FakeCdp::start();
    fake.script("Test.silent", silent);
    let client = CdpClient::connect_with_timeout(&fake.url(), Duration::from_millis(200)).await.unwrap();
    let started = std::time::Instant::now();
    let err = client.send("Test.silent", json!({}), None).await.unwrap_err();
    assert!(matches!(err, BrowserError::Timeout), "got {err:?}");
    assert!(started.elapsed() < WAIT);
}

// Test 5: the socket closes with a request pending; that request and every later send fail with Cdp.
#[tokio::test]
async fn closed_socket_fails_pending_and_later_requests() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        let _ = read_request(&mut ws).await;
        drop(ws);
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    let pending = client.send("Test.hang", json!({}), None).await.unwrap_err();
    assert!(matches!(pending, BrowserError::Cdp(_)), "pending got {pending:?}");
    let later = client.send("Test.after", json!({}), None).await.unwrap_err();
    assert!(matches!(later, BrowserError::Cdp(_)), "later got {later:?}");
    server.await.unwrap();
}

// Test 6: a 17 MiB text frame is rejected; the connection closes with Cdp.
#[tokio::test]
async fn oversized_frame_closes_connection_with_cdp_error() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        let _ = read_request(&mut ws).await;
        let big = "a".repeat(17 << 20);
        let _ = ws.send(Message::text(big)).await;
        while ws.next().await.is_some() {}
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    let err = client.send("Test.big", json!({}), None).await.unwrap_err();
    assert!(matches!(err, BrowserError::Cdp(_)), "got {err:?}");
    let later = client.send("Test.after", json!({}), None).await.unwrap_err();
    assert!(matches!(later, BrowserError::Cdp(_)), "later got {later:?}");
    server.abort();
}

// Test 7: truncated and non-JSON frames give Cdp("malformed"); on the wire they do not stop the connection.
#[test]
fn malformed_frames_are_typed_errors() {
    for bad in ["{\"id\":1,\"resu", "not json", "", "[1,2]", "{}", "{\"id\":\"x\"}", "{\"method\":5}"] {
        match parse_frame(bad) {
            Err(BrowserError::Cdp(msg)) => assert_eq!(msg, "malformed", "input {bad:?}"),
            other => panic!("input {bad:?} gave {other:?}"),
        }
    }
}

#[tokio::test]
async fn truncated_frame_on_the_wire_keeps_connection_usable() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        let req = read_request(&mut ws).await;
        ws.send(Message::text("{\"id\":1,\"resu")).await.unwrap();
        ws.send(Message::text("not json at all")).await.unwrap();
        send_frame(&mut ws, json!({"id": req["id"], "result": {"ok": true}})).await;
        while ws.next().await.is_some() {}
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    let v = client.send("Test.ping", json!({}), None).await.unwrap();
    assert_eq!(v["ok"], true);
    server.abort();
}

// Flood: 5000 events before the answer. The reader is not blocked by the flood, so the answer still arrives.
#[tokio::test]
async fn event_flood_does_not_block_responses() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        let req = read_request(&mut ws).await;
        for i in 0..5000 {
            send_frame(&mut ws, json!({"method": "Test.tick", "params": {"i": i}})).await;
        }
        send_frame(&mut ws, json!({"id": req["id"], "result": {"ok": true}})).await;
        while ws.next().await.is_some() {}
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    let mut events = client.subscribe();
    let v = client.send("Test.flood", json!({}), None).await.unwrap();
    assert_eq!(v["ok"], true);
    let got = tokio::time::timeout(WAIT, events.recv()).await.expect("in time");
    assert!(matches!(got, Ok(_) | Err(broadcast::error::RecvError::Lagged(_))), "got {got:?}");
    server.abort();
}

// Session routing: requests carry the session id, and a session sees only its own events.
#[tokio::test]
async fn session_handle_routes_requests_and_events() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut ws = accept(&listener).await;
        let req = read_request(&mut ws).await;
        assert_eq!(req["sessionId"], "S1");
        send_frame(&mut ws, json!({"id": req["id"], "result": {}})).await;
        send_frame(&mut ws, json!({"method": "Other.event", "sessionId": "S2", "params": {}})).await;
        send_frame(&mut ws, json!({"method": "Page.loadEventFired", "sessionId": "S1", "params": {"t": 1}}))
            .await;
        while ws.next().await.is_some() {}
    });
    let client = CdpClient::connect_with_timeout(&url, WAIT).await.unwrap();
    let session = SessionHandle::new(client.clone(), "S1");
    let mut events = session.subscribe();
    session.send("Page.enable", json!({})).await.unwrap();
    let ev = tokio::time::timeout(WAIT, events.recv()).await.expect("in time").expect("open");
    assert_eq!(ev.method, "Page.loadEventFired");
    assert_eq!(ev.params["t"], 1);
    server.abort();
}
