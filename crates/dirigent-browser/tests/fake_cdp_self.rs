//! Self tests of the fake CDP server (P4 PB2). Loopback only, no Chromium, no network.
#![cfg(feature = "testkit")]
#![allow(clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::time::Duration;

use dirigent_browser::testkit::{FakeCdp, Reply};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

type Client = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Connects a plain WebSocket client to the fake.
async fn connect(fake: &FakeCdp) -> Client {
    let (ws, _) = tokio_tungstenite::connect_async(fake.url()).await.expect("connect to fake");
    ws
}

/// Sends one CDP request and waits up to `wait` for the response with the same id.
async fn call(ws: &mut Client, id: u64, method: &str, params: Value, wait: Duration) -> Option<Value> {
    let req = json!({"id": id, "method": method, "params": params});
    ws.send(Message::text(req.to_string())).await.expect("send");
    let fut = async {
        loop {
            let frame = ws.next().await?.ok()?;
            if let Message::Text(text) = frame {
                let v: Value = serde_json::from_str(text.as_str()).ok()?;
                if v.get("id") == Some(&json!(id)) {
                    return Some(v);
                }
            }
        }
    };
    tokio::time::timeout(wait, fut).await.ok().flatten()
}

fn navigate_ok(_params: Value) -> Reply {
    Reply::Result(json!({"frameId": "F1", "loaderId": "L1"}))
}

fn silent(_params: Value) -> Reply {
    Reply::Silent
}

#[allow(clippy::needless_pass_by_value)] // `Handler` takes the params by value
fn echo_method(params: Value) -> Reply {
    Reply::Result(json!({"echo": params}))
}

fn boom(_params: Value) -> Reply {
    Reply::Error("scripted failure".to_owned())
}

// Test 1: start, connect and a scripted Page.navigate returns its result.
#[tokio::test]
async fn start_connect_and_scripted_navigate() {
    let fake = FakeCdp::start();
    fake.script("Page.navigate", navigate_ok);
    let mut ws = connect(&fake).await;
    let v = call(&mut ws, 1, "Page.navigate", json!({"url": "https://example.com"}), Duration::from_secs(5))
        .await
        .expect("response");
    assert_eq!(v["result"]["frameId"], "F1");
    assert_eq!(v["result"]["loaderId"], "L1");
}

// Test 2: received() lists 10 requests in send order.
#[tokio::test]
async fn received_keeps_send_order() {
    let fake = FakeCdp::start();
    fake.script("Test.echo", echo_method);
    let mut ws = connect(&fake).await;
    for i in 0..10u64 {
        let v =
            call(&mut ws, i, "Test.echo", json!({"n": i}), Duration::from_secs(5)).await.expect("response");
        assert_eq!(v["result"]["echo"]["n"], i);
    }
    let got = fake.received();
    assert_eq!(got.len(), 10);
    for (i, (method, params)) in got.iter().enumerate() {
        assert_eq!(method, "Test.echo");
        assert_eq!(params["n"], i as u64);
    }
}

// Test 3: Reply::Silent makes the client-side wait time out.
#[tokio::test]
async fn silent_reply_times_out_on_client() {
    let fake = FakeCdp::start();
    fake.script("Page.hang", silent);
    let mut ws = connect(&fake).await;
    let v = call(&mut ws, 7, "Page.hang", json!({}), Duration::from_millis(200)).await;
    assert!(v.is_none(), "a silent reply must not produce a response");
}

// Error replies carry the scripted message.
#[tokio::test]
async fn error_reply_carries_message() {
    let fake = FakeCdp::start();
    fake.script("Page.fail", boom);
    let mut ws = connect(&fake).await;
    let v = call(&mut ws, 3, "Page.fail", json!({}), Duration::from_secs(5)).await.expect("response");
    assert_eq!(v["error"]["message"], "scripted failure");
}

// Test 4: the bound address is loopback.
#[tokio::test]
async fn bound_address_is_loopback() {
    let fake = FakeCdp::start();
    assert!(fake.local_addr().ip().is_loopback());
    assert_eq!(fake.local_addr().ip().to_string(), "127.0.0.1");
}

// Test 5: close_all closes every connection; a second close_all is a no-op.
#[tokio::test]
async fn close_all_closes_connections_and_is_idempotent() {
    let fake = FakeCdp::start();
    let mut a = connect(&fake).await;
    let mut b = connect(&fake).await;
    fake.close_all();
    fake.close_all();
    for ws in [&mut a, &mut b] {
        let end = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match ws.next().await {
                    None | Some(Err(_) | Ok(Message::Close(_))) => break,
                    Some(Ok(_)) => {}
                }
            }
        })
        .await;
        assert!(end.is_ok(), "connection must close after close_all");
    }
}

// Events pushed with emit reach a connected client.
#[tokio::test]
async fn emitted_event_reaches_client() {
    let fake = FakeCdp::start();
    let mut ws = connect(&fake).await;
    // Give the server a moment to register the connection before emitting; poll the received log via a request.
    let _ = call(&mut ws, 0, "Test.noop", json!({}), Duration::from_millis(200)).await;
    fake.emit(json!({"method": "Page.frameNavigated", "params": {"n": 1}}));
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("event in time")
        .expect("stream open")
        .expect("frame");
    let Message::Text(text) = frame else { panic!("expected text frame") };
    let v: Value = serde_json::from_str(text.as_str()).expect("json");
    assert_eq!(v["method"], "Page.frameNavigated");
}
