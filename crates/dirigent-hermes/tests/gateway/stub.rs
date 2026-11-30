//! A scripted WebSocket gateway on 127.0.0.1 for the cases the fake Hermes cannot produce: a wrong echoed subprotocol,
//! no `gateway.ready`, answers in reverse order, no answers at all, replies of a chosen shape, and a dropped socket.
#![allow(dead_code)]
#![allow(clippy::result_large_err)]

use std::sync::{Arc, Mutex};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;

/// How the stub answers requests once connected.
#[derive(Clone, Debug)]
pub enum Mode {
    /// `{"method", "params"}` echoed back as the result; `gateway.ping` answers `{"ok": true}`.
    Echo,
    /// Collects this many requests, then answers them in reverse order.
    Reverse(usize),
    /// Reads everything and answers nothing.
    Silent,
    /// Answers every request with this result.
    Fixed(Value),
    /// Answers every request with an error of this code and the message `stub failure`.
    Fail(i64),
    /// Closes the socket when the first request that is not a ping arrives.
    DropOnRequest,
}

/// What the stub does at the handshake and afterwards.
#[derive(Clone, Debug)]
pub struct Spec {
    /// Subprotocol echoed in the upgrade answer; `None` echoes nothing.
    pub echo: Option<String>,
    /// Refuse the upgrade with this HTTP status.
    pub refuse: Option<u16>,
    /// Send `gateway.ready` after the upgrade.
    pub ready: bool,
    /// Frames sent right after `gateway.ready`.
    pub push: Vec<String>,
    /// How requests are answered.
    pub mode: Mode,
}

impl Spec {
    /// A well-behaved gateway in the given mode.
    pub fn new(mode: Mode) -> Self {
        Self { echo: Some("hermes-gateway-v1".into()), refuse: None, ready: true, push: Vec::new(), mode }
    }
}

/// What the stub has seen.
#[derive(Default)]
pub struct Seen {
    /// The ticket of every upgrade request (the part after `hermes-gateway-ticket.`).
    pub tickets: Vec<String>,
    /// Every JSON frame received after the upgrade.
    pub frames: Vec<Value>,
}

impl Seen {
    pub fn count(&self, method: &str) -> usize {
        self.frames.iter().filter(|frame| frame["method"] == method).count()
    }
}

pub struct Stub {
    pub url: String,
    pub seen: Arc<Mutex<Seen>>,
}

impl Stub {
    pub async fn start(spec: Spec) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind stub");
        let url = format!("ws://127.0.0.1:{}/api/ws", listener.local_addr().expect("stub address").port());
        let seen = Arc::new(Mutex::new(Seen::default()));
        let shared = seen.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, spec.clone(), shared.clone()));
            }
        });
        Self { url, seen }
    }
}

fn reject(status: u16) -> ErrorResponse {
    let mut response = ErrorResponse::new(Some("refused".to_owned()));
    *response.status_mut() = StatusCode::from_u16(status).expect("status");
    response
}

async fn serve(stream: tokio::net::TcpStream, spec: Spec, seen: Arc<Mutex<Seen>>) {
    let handshake_seen = seen.clone();
    let handshake_spec = spec.clone();
    let check = move |request: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
        let offered =
            request.headers().get("sec-websocket-protocol").and_then(|v| v.to_str().ok()).unwrap_or("");
        let ticket = offered.split(',').map(str::trim).find_map(|p| p.strip_prefix("hermes-gateway-ticket."));
        handshake_seen.lock().expect("seen").tickets.extend(ticket.map(str::to_owned));
        if let Some(status) = handshake_spec.refuse {
            return Err(reject(status));
        }
        if let Some(echo) = &handshake_spec.echo {
            response.headers_mut().insert("sec-websocket-protocol", echo.parse().expect("echo header"));
        }
        Ok(response)
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, check).await else { return };
    if spec.ready {
        let ready = json!({"jsonrpc": "2.0", "method": "event", "params": {"type": "gateway.ready", "payload": {"replay_epoch": "e1"}}});
        let _ = ws.send(Message::Text(ready.to_string().into())).await;
    }
    for frame in &spec.push {
        let _ = ws.send(Message::Text(frame.clone().into())).await;
    }
    let mut batch: Vec<Value> = Vec::new();
    while let Some(Ok(message)) = ws.next().await {
        let Message::Text(text) = message else { continue };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
        seen.lock().expect("seen").frames.push(frame.clone());
        let Some(method) = frame["method"].as_str().map(str::to_owned) else { continue };
        let Some(id) = frame.get("id").cloned().filter(|id| !id.is_null()) else { continue };
        let result = match (&spec.mode, method.as_str()) {
            (Mode::Silent, _) => continue,
            (Mode::DropOnRequest, "gateway.ping") => json!({"ok": true}),
            (Mode::DropOnRequest, _) => return,
            (_, "gateway.ping") => json!({"ok": true}),
            (Mode::Fail(code), _) => {
                let reply =
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": "stub failure"}});
                let _ = ws.send(Message::Text(reply.to_string().into())).await;
                continue;
            }
            (Mode::Fixed(value), _) => value.clone(),
            (Mode::Reverse(size), _) => {
                batch.push(json!({"id": id, "result": {"method": method, "params": frame["params"]}}));
                if batch.len() < *size {
                    continue;
                }
                for reply in batch.drain(..).rev() {
                    let frame = json!({"jsonrpc": "2.0", "id": reply["id"], "result": reply["result"]});
                    let _ = ws.send(Message::Text(frame.to_string().into())).await;
                }
                continue;
            }
            (Mode::Echo, _) => json!({"method": method, "params": frame["params"]}),
        };
        let reply = json!({"jsonrpc": "2.0", "id": id, "result": result});
        if ws.send(Message::Text(reply.to_string().into())).await.is_err() {
            return;
        }
    }
}

/// A plain HTTP listener that records every request and answers with scripted `(status, body)` pairs; the last
/// pair repeats. Used where the exact request or a hand-made body matters.
pub struct HttpStub {
    pub base: String,
    /// Request head and body of every request, as text.
    pub requests: Arc<Mutex<Vec<String>>>,
}

impl HttpStub {
    pub async fn start(replies: Vec<(u16, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http stub");
        let base = format!("http://127.0.0.1:{}", listener.local_addr().expect("stub address").port());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        tokio::spawn(async move {
            let mut served = 0_usize;
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut raw = Vec::new();
                let mut chunk = [0_u8; 4096];
                let wanted = loop {
                    let Ok(read @ 1..) = stream.read(&mut chunk).await else { break None };
                    raw.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&raw).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0_usize);
                        if body.len() >= length {
                            break Some(text);
                        }
                    }
                };
                let Some(request) = wanted else { continue };
                log.lock().expect("requests").push(request);
                let (status, body) = replies[served.min(replies.len() - 1)].clone();
                served += 1;
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        Self { base, requests }
    }
}
