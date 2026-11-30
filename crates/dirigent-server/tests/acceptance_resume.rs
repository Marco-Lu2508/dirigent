//! Acceptance tests 10-12: resume and resync, restart recovery, security headers.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const LIMIT: Duration = Duration::from_secs(10);

/// Longest wait for a session to reach a state the test waits for.
const STATE_WAIT: Duration = Duration::from_secs(5);

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(server: &TestServer, client: &Client) -> Ws {
    let mut request = server.ws_url().into_client_request().expect("request");
    request.headers_mut().insert("cookie", client.cookie.parse().expect("cookie header"));
    let (ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
    ws
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        if let Message::Text(text) = ws.next().await.expect("frame").expect("frame ok") {
            return serde_json::from_str(text.as_str()).expect("json");
        }
    }
}

/// Reads frames until `count` event frames arrived; returns their sequence numbers.
async fn event_seqs(ws: &mut Ws, count: usize) -> Vec<u64> {
    let mut seqs = Vec::new();
    while seqs.len() < count {
        let msg = next_json(ws).await;
        if msg["type"] == "event" {
            seqs.push(msg["seq"].as_u64().expect("seq"));
        }
    }
    seqs
}

/// Polls the store until the session has recorded `expected` `Idle` state changes, failing once `STATE_WAIT` has passed.
async fn wait_for_idle_count(server: &TestServer, id: &str, expected: usize) {
    let path = server.data_dir.join("dirigent.sqlite3");
    let session = dirigent_types::SessionId::new(id.to_owned());
    let deadline = tokio::time::Instant::now() + STATE_WAIT;
    loop {
        let store = dirigent_store::Store::open(&path).expect("open");
        let idle = store
            .load_events(&session)
            .expect("read events")
            .iter()
            .filter(|kind| {
                matches!(
                    kind,
                    dirigent_types::SessionEventKind::StateChanged(dirigent_types::SessionState::Idle)
                )
            })
            .count();
        if idle >= expected {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "only {idle} idle states after {STATE_WAIT:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Polls the store until the session has state `expected`, failing once `STATE_WAIT` has passed.
async fn wait_for_state(
    store: &dirigent_store::Store,
    id: &dirigent_types::SessionId,
    expected: &dirigent_types::SessionState,
) {
    let deadline = tokio::time::Instant::now() + STATE_WAIT;
    loop {
        let info = store.get_session(id).expect("read").expect("session exists");
        if info.state == *expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session stayed in {:?}, expected {expected:?}",
            info.state
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Test 10: events missed while disconnected are replayed exactly once after `resume`; a `since` older than the ring
/// yields `resync`.
#[tokio::test]
async fn t10_resume_replays_missed_events_once() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = connect(&server, &client).await;
        let hello = next_json(&mut ws).await;
        let before = hello["server_seq"].as_u64().expect("server_seq");

        let (_, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
        let session_id = created["id"].as_str().expect("id").to_owned();
        let seen = event_seqs(&mut ws, 3).await;
        let last_seen = *seen.last().expect("seen");
        drop(ws);

        // Events while disconnected: a prompt produces several more.
        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "hello" })).await;
        assert_eq!(status, 200);
        // Wait until the turn's `Idle` is committed to the store; only then are all its events replayable.
        wait_for_idle_count(&server, &session_id, 2).await;

        let mut resumed = connect(&server, &client).await;
        let hello = next_json(&mut resumed).await;
        assert_eq!(hello["type"], "hello");
        resumed
            .send(Message::Text(json!({ "type": "resume", "since": last_seen }).to_string().into()))
            .await
            .expect("send resume");
        let replayed = event_seqs(&mut resumed, 3).await;
        assert!(replayed.iter().all(|s| *s > last_seen), "replay starts after the resume point");
        assert_eq!(replayed[0], last_seen + 1, "no gap after resume");
        for pair in replayed.windows(2) {
            assert_eq!(pair[1], pair[0] + 1, "consecutive, no duplicates");
        }
        assert!(before < last_seen);

        // A resume point older than everything in the ring must yield resync.
        drop(resumed);
        let mut stale = connect(&server, &client).await;
        let _ = next_json(&mut stale).await;
        stale
            .send(Message::Text(json!({ "type": "resume", "since": 1u64 }).to_string().into()))
            .await
            .expect("send resume");
        let answer = next_json(&mut stale).await;
        assert_eq!(answer["type"], "resync", "a resume point older than the ring must yield resync");
    })
    .await
    .expect("timeout");
}

/// Test 11: a session left running in the store is `failed` with the reason "server restarted" after the app is built
/// again on the same data directory.
#[tokio::test]
async fn t11_restart_marks_running_sessions_failed() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let (_, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
        let session_id = dirigent_types::SessionId::new(created["id"].as_str().expect("id").to_owned());
        let store = dirigent_store::Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("open");
        // The session manager starts the driver in a background task and persists `Starting` and `Idle` from its
        // forward task. Wait until `Idle` is committed, so no earlier event can overwrite the state written below.
        wait_for_state(&store, &session_id, &dirigent_types::SessionState::Idle).await;
        // Use the store directly: mark the session as Running, as if a turn were in flight at the crash.
        store.update_session_state(&session_id, &dirigent_types::SessionState::Running, 1).expect("update");
        drop(store);
        // Once idle, the mock actor emits nothing more, so the forward task of the first server has no event left to
        // persist and cannot overwrite `Running` after this point.
        let dir = server.shutdown();

        let restarted = TestServer::start_on(Some(dir)).await;
        let store = dirigent_store::Store::open(&restarted.data_dir.join("dirigent.sqlite3")).expect("open");
        let info = store.get_session(&session_id).expect("read").expect("session exists");
        assert_eq!(
            info.state,
            dirigent_types::SessionState::Failed { reason: "server restarted".to_owned() }
        );
    })
    .await
    .expect("timeout");
}

/// Review finding 2: a `resume` sent after the two-second window is answered on the live connection. A resume point older
/// than the ring gets `resync`, and the live stream keeps working afterwards.
#[tokio::test]
async fn t13_late_resume_is_answered_after_window() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut ws = connect(&server, &client).await;
        let hello = next_json(&mut ws).await;
        assert_eq!(hello["type"], "hello");
        tokio::time::sleep(Duration::from_millis(2_500)).await;
        ws.send(Message::Text(json!({ "type": "resume", "since": 1u64 }).to_string().into()))
            .await
            .expect("send late resume");
        let answer = next_json(&mut ws).await;
        assert_eq!(
            answer["type"], "resync",
            "a late resume point older than the ring must be answered with resync"
        );
        let (status, _) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
        assert_eq!(status, 200);
        let event = event_seqs(&mut ws, 1).await;
        assert_eq!(event.len(), 1, "live events still arrive after a late resume");
    })
    .await
    .expect("timeout");
}

/// Test 12: security headers are present on API responses.
#[tokio::test]
async fn t12_security_headers_on_api_responses() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let resp = client
            .http
            .post(client.base.clone() + routes::LIST_AGENTS)
            .header(dirigent_protocol::CSRF_HEADER, &client.csrf)
            .json(&json!({}))
            .send()
            .await
            .expect("post");
        let headers = resp.headers();
        let csp = headers.get("content-security-policy").expect("csp").to_str().expect("str");
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert_eq!(headers.get("x-content-type-options").expect("nosniff"), "nosniff");
        assert_eq!(headers.get("referrer-policy").expect("referrer"), "no-referrer");
        assert_eq!(headers.get("cross-origin-opener-policy").expect("coop"), "same-origin");
    })
    .await
    .expect("timeout");
}
