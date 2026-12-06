//! `dirigent attach` acceptance tests (PI18 tests 1 to 5), run against a local stub server on 127.0.0.1.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::net::TcpListener as StdListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "../src/attach.rs"]
mod attach;
#[path = "../src/client.rs"]
mod client;
#[path = "../src/config.rs"]
mod config;
#[path = "../src/exit.rs"]
mod exit;
#[path = "../src/token.rs"]
mod token;

use dirigent_protocol::{PROTOCOL_VERSION, ws::ClientMessage, ws::ServerMessage};
use dirigent_types::{MessageId, SessionEvent, SessionEventKind, SessionId, SessionState};
use exit::Exit;
use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

const TOKEN: &str = "test-token-0000";
const SESSION: &str = "sess-1";
const COOKIE: &str = "cookie-1";
const CSRF: &str = "csrf-1";
/// Sequence number of the latest event: events 1..=5 are text chunks `a`..`e`, event 6 is `idle`.
const LATEST: u64 = 6;

/// How one WebSocket connection of the stub behaves.
#[derive(Clone, Copy, Default)]
struct Plan {
    /// Send this sequence number twice.
    dup: Option<u64>,
    /// Close the socket right after sending this sequence number.
    drop_after: Option<u64>,
    /// Stop sending after this sequence number and keep the socket open.
    hold_after: Option<u64>,
    /// Refuse the WebSocket upgrade with HTTP 401.
    refuse: bool,
}

/// What the stub recorded.
#[derive(Default)]
struct Rec {
    /// `since` values of the resume messages.
    resumes: Vec<u64>,
    /// WebSocket connection attempts, refused ones included.
    connections: usize,
}

struct Shared {
    plans: Mutex<VecDeque<Plan>>,
    rec: Mutex<Rec>,
}

/// A running stub: its base URL and what it recorded.
struct Stub {
    url: String,
    shared: Arc<Shared>,
}

impl Stub {
    fn resumes(&self) -> Vec<u64> {
        self.shared.rec.lock().unwrap().resumes.clone()
    }

    fn connections(&self) -> usize {
        self.shared.rec.lock().unwrap().connections
    }
}

/// Starts a stub. Connection `n` follows `plans[n]`; connections after the list use the default plan.
fn start(plans: Vec<Plan>) -> Stub {
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let shared = Arc::new(Shared { plans: Mutex::new(plans.into()), rec: Mutex::new(Rec::default()) });
    let state = shared.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            let listener = TcpListener::from_std(listener).unwrap();
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(handle(stream, state.clone()));
            }
        });
    });
    Stub { url: format!("http://127.0.0.1:{port}"), shared }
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

async fn handle(mut stream: TcpStream, shared: Arc<Shared>) {
    let Some((head, rest)) = read_head(&mut stream).await else {
        return;
    };
    let mut lines = head.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    if headers.get("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        websocket(stream, &shared, &headers).await;
        return;
    }
    let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let mut body = rest;
    while body.len() < len {
        let mut chunk = [0u8; 1024];
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    let (status, cookie, reply) = route(&method, &path, &headers, &body);
    let mut out =
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", reply.len());
    if let Some(cookie) = cookie {
        let _ = write!(out, "Set-Cookie: {cookie}\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    let _ = stream.write_all(out.as_bytes()).await;
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn cookie_ok(headers: &HashMap<String, String>) -> bool {
    headers.get("cookie").is_some_and(|c| c.contains(&format!("dirigent_session={COOKIE}")))
}

/// Pairing and bootstrap only; the stub has no other HTTP routes.
fn route(
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> (&'static str, Option<String>, String) {
    match (method, path) {
        ("POST", "/api/v1/pair") => {
            let ok = serde_json::from_slice::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v["token"].as_str().map(|t| t == TOKEN))
                .unwrap_or(false);
            if !ok {
                return ("401 Unauthorized", None, r#"{"error":"wrong access token"}"#.to_owned());
            }
            (
                "200 OK",
                Some(format!("dirigent_session={COOKIE}; Path=/; HttpOnly")),
                r#"{"ok":true}"#.to_owned(),
            )
        }
        ("POST", "/api/v1/bootstrap") if cookie_ok(headers) => {
            ("200 OK", None, format!(r#"{{"csrf_token":"{CSRF}"}}"#))
        }
        _ => ("401 Unauthorized", None, r#"{"error":"not paired"}"#.to_owned()),
    }
}

async fn send_event(ws: &mut WebSocketStream<TcpStream>, seq: u64) {
    let kind = if seq == LATEST {
        SessionEventKind::StateChanged(SessionState::Idle)
    } else {
        let letter = char::from(b'a' + u8::try_from(seq - 1).unwrap()).to_string();
        SessionEventKind::AgentMessageChunk { id: MessageId::new("m1"), text: letter }
    };
    let event = SessionEvent { session_id: SessionId::new(SESSION), kind };
    let text = serde_json::to_string(&ServerMessage::Event { seq, event }).unwrap();
    let _ = ws.send(Message::Text(text.into())).await;
}

async fn websocket(mut stream: TcpStream, shared: &Shared, headers: &HashMap<String, String>) {
    let plan = shared.plans.lock().unwrap().pop_front().unwrap_or_default();
    shared.rec.lock().unwrap().connections += 1;
    if plan.refuse || !cookie_ok(headers) {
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
    let hello = ServerMessage::Hello { protocol_version: PROTOCOL_VERSION, server_seq: LATEST };
    let _ = ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into())).await;
    let Some(Ok(Message::Text(text))) = ws.next().await else {
        return;
    };
    let Ok(ClientMessage::Resume { since }) = serde_json::from_str::<ClientMessage>(&text) else {
        return;
    };
    shared.rec.lock().unwrap().resumes.push(since);
    for seq in since + 1..=LATEST {
        send_event(&mut ws, seq).await;
        if plan.dup == Some(seq) {
            send_event(&mut ws, seq).await;
        }
        if plan.drop_after == Some(seq) {
            return;
        }
        if plan.hold_after == Some(seq) {
            break;
        }
    }
    while ws.next().await.is_some() {}
}

/// Runs `attach` against the stub with `from`, a cancel future and five 10 ms reconnect delays.
async fn attach<C: std::future::Future<Output = ()>>(
    stub: &Stub,
    from: u64,
    cancel: C,
) -> (Exit, String, String) {
    let base = url::Url::parse(&stub.url).unwrap();
    let session = client::Session::open(base, &token::CliToken::new(TOKEN.to_owned())).await.unwrap();
    let opts = attach::Options { from, json: false, backoff: vec![Duration::from_millis(10); 5] };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = attach::follow(&session, SESSION, &opts, cancel, &mut out, &mut err).await;
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

// Test 1: replay from 3 prints events 3..5 only, then exits when the session is idle.
#[tokio::test]
async fn replay_from_cursor_prints_only_later_events() {
    let stub = start(vec![]);
    let (code, out, _) = attach(&stub, 3, std::future::pending::<()>()).await;
    assert_eq!(code, Exit::Completed);
    assert_eq!(out, "cde");
    assert_eq!(stub.resumes(), vec![2]);
}

// Test 2: the socket drops after seq 4; the second connection asks for `from=4` and each event is printed once.
#[tokio::test]
async fn reconnect_resumes_from_last_seen_sequence() {
    let stub = start(vec![Plan { drop_after: Some(4), ..Plan::default() }]);
    let (code, out, _) = attach(&stub, 1, std::future::pending::<()>()).await;
    assert_eq!(code, Exit::Completed);
    assert_eq!(out, "abcde");
    assert_eq!(stub.resumes(), vec![0, 4]);
}

// Test 3: seq 4 arrives twice; it is printed once and stderr reports one duplicate.
#[tokio::test]
async fn duplicate_event_is_printed_once_and_counted() {
    let stub = start(vec![Plan { dup: Some(4), ..Plan::default() }]);
    let (code, out, err) = attach(&stub, 1, std::future::pending::<()>()).await;
    assert_eq!(code, Exit::Completed);
    assert_eq!(out, "abcde");
    assert!(err.contains("dropped 1 duplicate"), "stderr: {err}");
}

// Test 4: the first socket drops and the five retries are refused: six connections in all, exit 3.
#[tokio::test]
async fn five_failed_reconnects_exit_unreachable() {
    let mut plans = vec![Plan { drop_after: Some(1), ..Plan::default() }];
    plans.extend(std::iter::repeat_n(Plan { refuse: true, ..Plan::default() }, 5));
    let stub = start(plans);
    let (code, out, err) = attach(&stub, 1, std::future::pending::<()>()).await;
    assert_eq!(code, Exit::Unreachable);
    assert_eq!(out, "a");
    assert_eq!(stub.connections(), 6);
    assert_eq!(stub.resumes(), vec![0]);
    assert!(err.contains("giving up after 5 failed reconnects"), "stderr: {err}");
}

// Test 5: cancellation exits 0 and sends no further request (no reconnect, no second resume).
#[tokio::test]
async fn cancel_exits_zero_without_further_requests() {
    let stub = start(vec![Plan { hold_after: Some(2), ..Plan::default() }]);
    let (code, out, _) = attach(&stub, 1, tokio::time::sleep(Duration::from_millis(300))).await;
    assert_eq!(code, Exit::Completed);
    assert_eq!(out, "ab");
    assert_eq!(stub.connections(), 1);
    assert_eq!(stub.resumes(), vec![0]);
}
