//! Local stub of the Dirigent server for the `ask` tests: HTTP/1.1 for pairing, bootstrap, ask and permission answers,
//! and a WebSocket event stream. It listens on 127.0.0.1 in a background thread; no network is used.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::TcpListener as StdListener;
use std::sync::{Arc, Mutex};

use dirigent_protocol::{PROTOCOL_VERSION, ws::ClientMessage, ws::ServerMessage};
use dirigent_types::{
    MessageId, NoticeLevel, PermissionOption, PermissionOptionKind, PermissionRequest, PermissionRequestId,
    SessionEvent, SessionEventKind, SessionId, StopReason, TranscriptItem,
};
use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

/// The access token the stub accepts. Tests put it in `DIRIGENT_TOKEN`.
pub const TOKEN: &str = "test-token-0000";
/// Session id the stub reports and tags its events with.
pub const SESSION: &str = "sess-1";
/// Turn id the stub reports.
pub const TURN: &str = "turn-1";
const COOKIE: &str = "cookie-1";
const CSRF: &str = "csrf-1";

/// What the stub saw from the client.
#[derive(Default)]
pub struct Recorded {
    /// Bodies of the ask requests.
    pub asks: Vec<String>,
    /// Bodies of the permission answers.
    pub answers: Vec<String>,
    /// `since` values of the resume messages.
    pub resumes: Vec<u64>,
}

struct State {
    events: Vec<SessionEventKind>,
    rec: Arc<Mutex<Recorded>>,
    ask_seen: Notify,
}

/// A running stub: its base URL and what it recorded.
pub struct Stub {
    /// Base URL, `http://127.0.0.1:<port>`.
    pub url: String,
    /// Recorded requests.
    pub rec: Arc<Mutex<Recorded>>,
}

/// Starts a stub whose turn streams `events` (numbered from 1) once the ask request has arrived.
pub fn start(events: Vec<SessionEventKind>) -> Stub {
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let rec = Arc::new(Mutex::new(Recorded::default()));
    let state = Arc::new(State { events, rec: rec.clone(), ask_seen: Notify::new() });
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            let listener = TcpListener::from_std(listener).unwrap();
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(handle(stream, state.clone()));
            }
        });
    });
    Stub { url: format!("http://127.0.0.1:{port}"), rec }
}

/// Assistant text delta.
pub fn chunk(text: &str) -> SessionEventKind {
    SessionEventKind::AgentMessageChunk { id: MessageId::new("m1"), text: text.to_owned() }
}

/// Notice item with the given level.
pub fn notice(level: NoticeLevel, text: &str) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text: text.to_owned() })
}

/// The turn ended normally.
pub fn turn_ended() -> SessionEventKind {
    SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }
}

/// A permission request that is not answered yet; the reject option is `reject`.
pub fn permission() -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
        id: PermissionRequestId::new("perm-1"),
        tool_call_id: None,
        title: "run a command".to_owned(),
        options: vec![
            PermissionOption {
                id: "allow".to_owned(),
                name: "Allow".to_owned(),
                kind: PermissionOptionKind::AllowOnce,
            },
            PermissionOption {
                id: "reject".to_owned(),
                name: "Reject".to_owned(),
                kind: PermissionOptionKind::RejectOnce,
            },
        ],
        resolution: None,
    }))
}

async fn read_head(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Some((String::from_utf8_lossy(&buf[..pos]).into_owned(), buf[pos + 4..].to_vec()));
        }
        let mut chunk = [0u8; 1024];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || buf.len() > 65_536 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

async fn read_body(stream: &mut TcpStream, mut body: Vec<u8>, len: usize) -> Vec<u8> {
    while body.len() < len {
        let mut chunk = [0u8; 1024];
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(len);
    body
}

async fn handle(mut stream: TcpStream, state: Arc<State>) {
    let Some((head, rest)) = read_head(&mut stream).await else {
        return;
    };
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    if headers.get("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        websocket(stream, &state, &headers).await;
        return;
    }
    let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let body = read_body(&mut stream, rest, len).await;
    let (status, extra, reply) = route(&state, &method, &path, &headers, &body);
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.len()
    );
    for (name, value) in extra {
        let _ = write!(out, "{name}: {value}\r\n");
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes()).await;
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn cookie_ok(headers: &HashMap<String, String>) -> bool {
    headers.get("cookie").is_some_and(|c| c.contains(&format!("dirigent_session={COOKIE}")))
}

fn csrf_ok(headers: &HashMap<String, String>) -> bool {
    headers.get("x-dirigent-csrf").map(String::as_str) == Some(CSRF)
}

type Reply = (&'static str, Vec<(&'static str, String)>, String);

fn route(state: &State, method: &str, path: &str, headers: &HashMap<String, String>, body: &[u8]) -> Reply {
    match (method, path) {
        ("POST", "/api/v1/pair") => {
            let token_ok = serde_json::from_slice::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v["token"].as_str().map(|t| t == TOKEN))
                .unwrap_or(false);
            if !token_ok {
                return ("401 Unauthorized", vec![], r#"{"error":"wrong access token"}"#.to_owned());
            }
            let cookie = format!("dirigent_session={COOKIE}; Path=/; HttpOnly");
            ("200 OK", vec![("Set-Cookie", cookie)], r#"{"ok":true}"#.to_owned())
        }
        ("POST", "/api/v1/bootstrap") if cookie_ok(headers) => {
            ("200 OK", vec![], format!(r#"{{"csrf_token":"{CSRF}"}}"#))
        }
        ("POST", "/api/v1/cli/ask") if cookie_ok(headers) && csrf_ok(headers) => {
            state.rec.lock().unwrap().asks.push(String::from_utf8_lossy(body).into_owned());
            state.ask_seen.notify_one();
            ("200 OK", vec![], format!(r#"{{"session":"{SESSION}","turn":"{TURN}"}}"#))
        }
        ("POST", "/api/v1/sessions/permission") if cookie_ok(headers) && csrf_ok(headers) => {
            state.rec.lock().unwrap().answers.push(String::from_utf8_lossy(body).into_owned());
            ("200 OK", vec![], r#"{"ok":true}"#.to_owned())
        }
        _ => ("401 Unauthorized", vec![], r#"{"error":"not paired"}"#.to_owned()),
    }
}

async fn send(ws: &mut WebSocketStream<TcpStream>, msg: &ServerMessage) {
    let text = serde_json::to_string(msg).unwrap();
    let _ = ws.send(Message::Text(text.into())).await;
}

async fn websocket(mut stream: TcpStream, state: &State, headers: &HashMap<String, String>) {
    if !cookie_ok(headers) {
        let _ = stream
            .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }
    let key = headers.get("sec-websocket-key").cloned().unwrap_or_default();
    let accept = derive_accept_key(key.as_bytes());
    let reply = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if stream.write_all(reply.as_bytes()).await.is_err() {
        return;
    }
    let mut ws = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
    send(&mut ws, &ServerMessage::Hello { protocol_version: PROTOCOL_VERSION, server_seq: 0 }).await;
    if let Some(Ok(Message::Text(text))) = ws.next().await
        && let Ok(ClientMessage::Resume { since }) = serde_json::from_str::<ClientMessage>(&text)
    {
        state.rec.lock().unwrap().resumes.push(since);
    }
    state.ask_seen.notified().await;
    for (i, kind) in state.events.iter().enumerate() {
        let event = SessionEvent { session_id: SessionId::new(SESSION), kind: kind.clone() };
        send(&mut ws, &ServerMessage::Event { seq: i as u64 + 1, event }).await;
    }
    while ws.next().await.is_some() {}
}
