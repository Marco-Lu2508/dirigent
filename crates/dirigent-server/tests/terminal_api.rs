//! TERM7 acceptance tests: the terminal REST routes and the terminal stream, through the real app and HTTP server.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_protocol::{CSRF_HEADER, routes};
use futures::StreamExt;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Largest decoded input the route accepts.
const INPUT_CAP: usize = 64 * 1024;

/// GET with the session cookie; returns the status and the body text.
async fn get_status(client: &Client, path: &str) -> (u16, String) {
    let resp = client
        .http
        .get(format!("{}{path}", client.base))
        .header("cookie", client.cookie.clone())
        .send()
        .await
        .expect("request");
    let status = resp.status().as_u16();
    (status, resp.text().await.unwrap_or_default())
}

/// POST JSON with the session cookie and the CSRF header; returns the status and the body text.
async fn post_raw_json(client: &Client, path: &str, body: &Value) -> (u16, String) {
    let resp = client
        .http
        .post(format!("{}{path}", client.base))
        .header("cookie", client.cookie.clone())
        .header(CSRF_HEADER, client.csrf.clone())
        .json(body)
        .send()
        .await
        .expect("request");
    let status = resp.status().as_u16();
    (status, resp.text().await.unwrap_or_default())
}

/// Creates a mock-agent chat session for `client` and returns its id.
async fn create_session(client: &Client) -> String {
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200, "creating a session: {created}");
    created["id"].as_str().expect("session id").to_owned()
}

/// Path of a terminal route with `{id}` filled in.
fn term_path(template: &str, id: &str) -> String {
    template.replace("{id}", id)
}

/// Creates a shell terminal for `session` through `client`; returns the status and body.
async fn create_terminal(client: &Client, session: &str) -> (u16, Value) {
    client
        .post_json(routes::TERM_CREATE, &json!({ "session": session, "sandbox": false, "shell": "/bin/sh" }))
        .await
}

#[tokio::test]
async fn test1_create_returns_running_terminal() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (status, info) = create_terminal(&client, &session).await;
    assert_eq!(status, 200, "create: {info}");
    assert_eq!(info["state"], "running");
    assert_eq!(info["session"], session);
}

#[tokio::test]
async fn test2_list_without_cookie_is_401_and_leaks_no_id() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();

    let bare = reqwest::Client::new();
    let resp = bare.get(format!("{}{}", client.base, routes::TERM_LIST)).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 401);
    let body = resp.text().await.unwrap();
    assert!(!body.contains(&id), "401 body must not contain the terminal id: {body}");
}

#[tokio::test]
async fn test3_foreign_session_gets_404_not_403() {
    let server = TestServer::start().await;
    let owner = Client::pair(&server).await;
    let session = create_session(&owner).await;
    let (_, info) = create_terminal(&owner, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();

    let other = Client::pair(&server).await;
    let (status, _) = get_status(&other, &term_path(routes::TERM_GET, &id)).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn test4_mutating_route_without_csrf_is_403() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();

    // Cookie present, CSRF header absent.
    let resp = client
        .http
        .post(format!("{}{}", client.base, term_path(routes::TERM_INPUT, &id)))
        .header("cookie", client.cookie.clone())
        .json(&json!({ "data_b64": STANDARD.encode(b"echo x\n") }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);
}

#[tokio::test]
async fn test5_input_over_64_kib_is_413() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();

    let oversized = vec![b'a'; INPUT_CAP + 1];
    let (status, body) = post_raw_json(
        &client,
        &term_path(routes::TERM_INPUT, &id),
        &json!({ "data_b64": STANDARD.encode(&oversized) }),
    )
    .await;
    assert_eq!(status, 413, "body: {body}");
}

#[tokio::test]
async fn test6_stream_with_foreign_origin_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();

    let url = format!("ws://{}{}", server.addr, term_path(routes::TERM_STREAM, &id));
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("cookie", client.cookie.parse().unwrap());
    request.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
    let result = tokio_tungstenite::connect_async(request).await;
    match result {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => assert_eq!(resp.status().as_u16(), 403),
        other => panic!("foreign Origin must be refused with 403, got {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn test6b_stream_fresh_connection_starts_with_snapshot() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();
    let term = term_path(routes::TERM_INPUT, &id);

    // `seq` advances once per PTY read, so the lines are paced to land in separate reads. 400 paced lines push seq
    // past 300 and evict seq 1 from the 256-frame ring: the spec's "since=0 after 300 frames" case.
    let script = b"i=0; while [ $i -lt 400 ]; do echo line$i; sleep 0.01; i=$((i+1)); done\n";
    let (status, _) = post_raw_json(&client, &term, &json!({ "data_b64": STANDARD.encode(script) })).await;
    assert_eq!(status, 204);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(40);
    loop {
        let (status, raw) = get_status(&client, &term_path(routes::TERM_SNAPSHOT, &id)).await;
        assert_eq!(status, 200, "snapshot: {raw}");
        let snap: Value = serde_json::from_str(&raw).unwrap();
        if snap["seq"].as_u64().unwrap() >= 300 {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "terminal produced fewer than 300 frames");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let url = format!("ws://{}{}?since=0", server.addr, term_path(routes::TERM_STREAM, &id));
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("cookie", client.cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
    let first = ws.next().await.expect("a message").expect("frame");
    let Message::Text(body) = first else { panic!("expected a text frame") };
    let value: Value = serde_json::from_str(body.as_str()).unwrap();
    assert_eq!(value["type"], "snapshot", "evicted since must start with a snapshot, got {value}");
}

#[tokio::test]
async fn bad_resize_is_400() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();

    for bad in [json!({ "cols": 0, "rows": 24 }), json!({ "cols": 80, "rows": 501 })] {
        let (status, body) = post_raw_json(&client, &term_path(routes::TERM_RESIZE, &id), &bad).await;
        assert_eq!(status, 400, "resize {bad}: {body}");
    }
}

#[tokio::test]
async fn foreign_session_input_and_close_are_404() {
    let server = TestServer::start().await;
    let owner = Client::pair(&server).await;
    let session = create_session(&owner).await;
    let (_, info) = create_terminal(&owner, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();
    let other = Client::pair(&server).await;

    let (status, _) = post_raw_json(
        &other,
        &term_path(routes::TERM_INPUT, &id),
        &json!({ "data_b64": STANDARD.encode(b"x") }),
    )
    .await;
    assert_eq!(status, 404);

    let resp = other
        .http
        .delete(format!("{}{}", other.base, term_path(routes::TERM_CLOSE, &id)))
        .header("cookie", other.cookie.clone())
        .header(CSRF_HEADER, other.csrf.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 404);
}

/// Text of every run in a frame or snapshot message, concatenated.
fn message_text(value: &Value) -> String {
    let mut out = String::new();
    let rows = value["data"]["rows"].as_array().or_else(|| value["data"]["rows_content"].as_array());
    for row in rows.into_iter().flatten() {
        for run in row["runs"].as_array().into_iter().flatten() {
            out.push_str(run["text"].as_str().unwrap_or_default());
        }
    }
    out
}

#[tokio::test]
async fn test7_since_last_seq_replays_exactly_one_frame_with_b() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();
    let term = term_path(routes::TERM_INPUT, &id);

    let (status, _) =
        post_raw_json(&client, &term, &json!({ "data_b64": STANDARD.encode(b"echo A$((1+1))\n") })).await;
    assert_eq!(status, 204);
    // Wait until the screen shows the output A2 (not the typed echo), then take the snapshot whose seq is the last one.
    let snap = wait_snapshot_with(&client, &id, "A2").await;
    let since = snap["seq"].as_u64().unwrap();

    let (status, _) =
        post_raw_json(&client, &term, &json!({ "data_b64": STANDARD.encode(b"echo B$((2+2))\n") })).await;
    assert_eq!(status, 204);
    let _ = wait_snapshot_with(&client, &id, "B4").await;

    let url = format!("ws://{}{}?since={since}", server.addr, term_path(routes::TERM_STREAM, &id));
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("cookie", client.cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
    // The replay is the frames after `since`, in order and without a gap, and never a snapshot. How the typed echo and
    // the output `B4` are split over frames depends on how the shell's writes arrive, so the test does not assume that
    // the first frame already holds `B4`: it reads frames until `B4` shows up (the first frame may hold only the echo).
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut last_seq = since;
    let mut seen = String::new();
    while !seen.contains("B4") {
        let next = tokio::time::timeout_at(deadline, ws.next()).await.expect("B4 did not arrive within 10 s");
        let Message::Text(body) = next.expect("message").expect("frame") else { panic!("expected text") };
        let value: Value = serde_json::from_str(body.as_str()).unwrap();
        assert_eq!(
            value["type"], "frame",
            "a replay after `since` must be frames, never a snapshot: {value}"
        );
        let seq = value["data"]["seq"].as_u64().expect("frame seq");
        assert_eq!(seq, last_seq + 1, "replayed frames must follow `since` without a gap: {value}");
        last_seq = seq;
        seen.push_str(&message_text(&value));
    }
    assert!(last_seq > since, "at least one frame must have been replayed after since={since}");
}

/// Polls the snapshot until its text contains `needle`, then returns the snapshot message's data.
async fn wait_snapshot_with(client: &Client, id: &str, needle: &str) -> Value {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let (status, raw) = get_status(client, &term_path(routes::TERM_SNAPSHOT, id)).await;
        assert_eq!(status, 200, "snapshot: {raw}");
        let snap: Value = serde_json::from_str(&raw).unwrap();
        if message_text(&json!({ "data": snap })).contains(needle) {
            return snap;
        }
        assert!(tokio::time::Instant::now() < deadline, "screen never showed {needle}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// Digits of the shell pid, read from the screen line `PID:<pid>`. The typed command spells `P""ID`, so only the
/// output line matches.
fn pid_from_screen(text: &str) -> Option<u32> {
    let rest = text.split("PID:").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[tokio::test]
async fn close_stops_the_child_process() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = create_session(&client).await;
    let (_, info) = create_terminal(&client, &session).await;
    let id = info["id"].as_str().unwrap().to_owned();
    let term = term_path(routes::TERM_INPUT, &id);

    let (status, _) =
        post_raw_json(&client, &term, &json!({ "data_b64": STANDARD.encode(b"echo P\"\"ID:$$\n") })).await;
    assert_eq!(status, 204);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let pid = loop {
        let (_, raw) = get_status(&client, &term_path(routes::TERM_SNAPSHOT, &id)).await;
        let snap: Value = serde_json::from_str(&raw).unwrap();
        if let Some(pid) = pid_from_screen(&message_text(&json!({ "data": snap }))) {
            break pid;
        }
        assert!(tokio::time::Instant::now() < deadline, "shell pid never appeared on the screen");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };

    let resp = client
        .http
        .delete(format!("{}{}", client.base, term_path(routes::TERM_CLOSE, &id)))
        .header("cookie", client.cookie.clone())
        .header(CSRF_HEADER, client.csrf.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 204);

    // The process must be gone (or a zombie that is already reaped). Checked on /proc, not assumed.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        let alive = match stat {
            Err(_) => false,
            Ok(text) => text.rsplit(')').next().is_some_and(|tail| !tail.trim_start().starts_with('Z')),
        };
        if !alive {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "shell process {pid} still alive after close");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
