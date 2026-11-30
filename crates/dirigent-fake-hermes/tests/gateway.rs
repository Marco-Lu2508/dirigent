//! Acceptance tests H3-2 and H3-3: the fake gateway refuses reused, missing and origin-bearing tickets and unknown
//! parameter keys, and `gateway attach --json` prints `absent` (exit 5) before `--start` and `ready` (exit 0) after.

#![allow(clippy::expect_used)]

mod support;

use std::process::Command;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{TicketClient, bin, http_get, start_gateway, ws_port};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// An open client WebSocket.
type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Makes a fresh temp `HERMES_HOME`.
fn home() -> tempfile::TempDir {
    tempfile::tempdir().expect("temp home")
}

/// Opens a WebSocket with the given subprotocol header and optional `Origin`; returns the socket or the error text.
async fn ws_connect(port: u16, protocols: &str, origin: Option<&str>) -> Result<Socket, String> {
    let mut request =
        format!("ws://127.0.0.1:{port}/api/ws").into_client_request().map_err(|e| e.to_string())?;
    request
        .headers_mut()
        .insert("sec-websocket-protocol", protocols.parse().map_err(|_| "bad protocol header")?);
    if let Some(origin) = origin {
        request.headers_mut().insert("origin", origin.parse().map_err(|_| "bad origin")?);
    }
    tokio_tungstenite::connect_async(request).await.map(|(ws, _)| ws).map_err(|e| e.to_string())
}

/// Sends one JSON-RPC request on `ws` and returns the reply that carries an id.
async fn rpc(ws: &mut Socket, method: &str, params: Value) -> Value {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    ws.send(Message::Text(request.to_string().into())).await.expect("send rpc");
    while let Some(Ok(Message::Text(text))) = ws.next().await {
        let value: Value = serde_json::from_str(&text).expect("json");
        if value.get("id").is_some() {
            return value;
        }
    }
    panic!("socket closed before the reply");
}

/// H3-2a: a WebSocket ticket works once; reusing it, or sending none, fails the handshake.
#[tokio::test]
async fn h3_2a_reused_and_missing_tickets_are_refused() {
    let dir = home();
    let _gateway = start_gateway(dir.path());
    let mut tickets = TicketClient::start(dir.path());
    let port = ws_port(dir.path());
    let ticket = tickets.ticket("interactive");

    let protocols = format!("hermes-gateway-v1, hermes-gateway-ticket.{ticket}");
    let first = ws_connect(port, &protocols, None).await;
    assert!(first.is_ok(), "first use must succeed: {:?}", first.err());
    let reused = ws_connect(port, &protocols, None).await;
    assert!(reused.is_err(), "reused ticket must be refused");
    let missing = ws_connect(port, "hermes-gateway-v1", None).await;
    assert!(missing.is_err(), "missing ticket must be refused");
}

/// H3-2b: a WebSocket with a browser `Origin` header is refused even with a valid ticket.
#[tokio::test]
async fn h3_2b_origin_header_is_refused() {
    let dir = home();
    let _gateway = start_gateway(dir.path());
    let mut tickets = TicketClient::start(dir.path());
    let port = ws_port(dir.path());
    let ticket = tickets.ticket("interactive");
    let protocols = format!("hermes-gateway-v1, hermes-gateway-ticket.{ticket}");
    let refused = ws_connect(port, &protocols, Some("http://localhost:3000")).await;
    assert!(refused.is_err(), "browser origin must be refused");
}

/// H3-2c: an unknown parameter key gets error 4001 ("client and backend out of sync"); known keys answer.
#[tokio::test]
async fn h3_2c_unknown_parameter_key_is_out_of_sync() {
    let dir = home();
    let _gateway = start_gateway(dir.path());
    let mut tickets = TicketClient::start(dir.path());
    let port = ws_port(dir.path());
    let ticket = tickets.ticket("interactive");
    let protocols = format!("hermes-gateway-v1, hermes-gateway-ticket.{ticket}");
    let mut ws = ws_connect(port, &protocols, None).await.expect("connect");

    let reply = rpc(&mut ws, "session.list", json!({"scope": "stored", "bogus": 1})).await;
    assert_eq!(reply["error"]["code"], json!(4001), "reply: {reply}");
    let ok = rpc(&mut ws, "session.list", json!({"scope": "stored"})).await;
    assert!(ok.get("result").is_some(), "known keys must answer: {ok}");
}

/// H3-2d: native HTTP needs a fresh `native-http` ticket, refuses reuse and missing tickets, and refuses an `Origin`.
#[test]
fn h3_2d_http_tickets_are_single_use_and_origin_free() {
    let dir = home();
    let _gateway = start_gateway(dir.path());
    let mut tickets = TicketClient::start(dir.path());
    let port = ws_port(dir.path());

    let ticket = tickets.ticket("native-http");
    let (status, body) = http_get(port, "/api/skills", &[("x-hermes-gateway-ticket", ticket.as_str())]);
    assert_eq!(status, 200, "body: {body}");
    let (reused, _) = http_get(port, "/api/skills", &[("x-hermes-gateway-ticket", ticket.as_str())]);
    assert_eq!(reused, 401, "reused HTTP ticket must be refused");
    let (missing, _) = http_get(port, "/api/skills", &[]);
    assert_eq!(missing, 401, "missing HTTP ticket must be refused");

    let fresh = tickets.ticket("native-http");
    let (origin, _) =
        http_get(port, "/api/skills", &[("x-hermes-gateway-ticket", fresh.as_str()), ("origin", "http://x")]);
    assert_eq!(origin, 403, "origin header must be refused");
}

/// H3-3: `attach --json` prints `absent` with exit 5 before `--start`, then `ready` with exit 0 after it.
#[test]
fn h3_3_attach_absent_then_ready() {
    let dir = home();
    let run = |extra: &[&str]| {
        let output = Command::new(bin())
            .args(["gateway", "attach", "--json"])
            .args(extra)
            .env("HERMES_HOME", dir.path())
            .env("DIRIGENT_FAKE_HERMES_LIFETIME_SECS", "60")
            .output()
            .expect("run attach");
        let verdict: Value = serde_json::from_slice(&output.stdout).expect("verdict json");
        (output.status.code(), verdict)
    };

    let (code, verdict) = run(&[]);
    assert_eq!(code, Some(5), "absent exit code");
    assert_eq!(verdict["state"], json!("absent"));

    let (code, verdict) = run(&["--start"]);
    assert_eq!(code, Some(0), "ready exit code");
    assert_eq!(verdict["state"], json!("ready"));
    assert!(verdict["ticket"].as_str().is_some_and(|t| !t.is_empty()));
    assert_eq!(verdict["protocols"], json!(["hermes-gateway-v1"]));
    assert!(verdict["url"].as_str().is_some_and(|u| u.starts_with("ws://127.0.0.1:")));
    // The gateway started by --start keeps running; stop it through its pid file.
    if let Ok(pid) = std::fs::read_to_string(dir.path().join("gateway.pid")) {
        let _ = Command::new("kill").arg(pid.trim()).status();
    }
}
