//! ED16 acceptance tests: the search endpoints and the content stream, through the real HTTP and WebSocket stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::Path;
use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_types::SearchOptions;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Longest a frame may take in a test that expects one.
const WAIT: Duration = Duration::from_secs(20);

/// Starts a server with `root` as the only project root, pairs a client and adds `root` as a project.
async fn start(root: &Path) -> (TestServer, Client, String) {
    let canonical = fs::canonicalize(root).unwrap().display().to_string();
    let options = TestOptions {
        settings: Some(json!({ "general": { "project_roots": [canonical] } })),
        ..TestOptions::default()
    };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": root.display().to_string() })).await;
    assert_eq!(status, 200, "adding the project: {body}");
    let id = body["id"].as_str().unwrap().to_owned();
    (server, client, id)
}

/// Opens an event stream with the session cookie of `client` and sends `resume` at the hello sequence, so the
/// live events flow at once instead of after the resume window.
async fn stream_for(server: &TestServer, client: &Client) -> Ws {
    let mut request = server.ws_url().into_client_request().unwrap();
    request.headers_mut().insert("cookie", client.cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let hello = next_frame(&mut ws, WAIT).await.expect("hello");
    assert_eq!(hello["type"], "hello", "first frame: {hello}");
    let since = hello["server_seq"].as_u64().unwrap();
    ws.send(Message::Text(json!({ "type": "resume", "since": since }).to_string().into())).await.unwrap();
    ws
}

/// The next text frame as JSON, or `None` when nothing arrives within `wait` or the socket closes.
async fn next_frame(ws: &mut Ws, wait: Duration) -> Option<Value> {
    loop {
        let item = tokio::time::timeout(wait, ws.next()).await.ok()?;
        match item? {
            Ok(Message::Text(text)) => return Some(serde_json::from_str(text.as_str()).unwrap()),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// The search event inside a frame when the frame is a `GlobalEvent::Search` of `search_id`.
fn search_event<'a>(frame: &'a Value, search_id: &str) -> Option<&'a Value> {
    let event = &frame["event"];
    (event["type"] == "search" && event["data"]["search_id"] == search_id).then(|| &event["data"]["event"])
}

/// Reads frames until the `done` or `failed` event of `search_id` and returns every event of that search.
async fn collect_search(ws: &mut Ws, search_id: &str) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let frame = next_frame(ws, WAIT).await.expect("the stream ended before the search finished");
        if let Some(ev) = search_event(&frame, search_id) {
            events.push(ev.clone());
            if ev["type"] == "done" || ev["type"] == "failed" {
                return events;
            }
        }
    }
}

/// Starts a content search of project `root` and returns the status and body.
async fn start_search(client: &Client, root: &str, query: &str, options: Value) -> (u16, Value) {
    client
        .post_json(routes::SEARCH_CONTENT_START, &json!({ "root": root, "query": query, "options": options }))
        .await
}

/// The default options, as the wire form.
fn default_options() -> Value {
    serde_json::to_value(SearchOptions::default()).unwrap()
}

/// Writes `n` synthetic files `f<i>.txt`, each holding one line `foo`.
fn many_files(dir: &Path, n: usize) {
    fs::create_dir_all(dir).unwrap();
    for i in 0..n {
        fs::write(dir.join(format!("f{i}.txt")), "foo\n").unwrap();
    }
}

#[tokio::test]
async fn content_search_streams_matches_then_done() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "foo bar\nfoo\n").unwrap();
    fs::write(root.join("b.txt"), "nothing here\n").unwrap();
    let (server, client, id) = start(&root).await;
    let mut ws = stream_for(&server, &client).await;
    let (status, body) = start_search(&client, &id, "foo", default_options()).await;
    assert_eq!(status, 200, "{body}");
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    assert_eq!(search_id.len(), 32, "a 128-bit hex id");
    assert!(search_id.bytes().all(|b| b.is_ascii_hexdigit()));
    let events = collect_search(&mut ws, &search_id).await;
    let matches: usize = events
        .iter()
        .filter(|e| e["type"] == "batch")
        .map(|e| e["data"]["matches"].as_array().unwrap().len())
        .sum();
    assert_eq!(matches, 2, "two lines of a.txt hold foo: {events:?}");
    assert_eq!(events.last().unwrap()["type"], "done");
}

#[tokio::test]
async fn fuzzy_finder_honours_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "x\n").unwrap();
    fs::write(root.join("b.txt"), "x\n").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, body) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": id, "query": "a", "limit": 1 })).await;
    assert_eq!(status, 200, "{body}");
    let matches = body["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{body}");
    assert_eq!(matches[0]["path"], "a.txt");
}

#[tokio::test]
async fn concurrency_cap_refuses_the_fifth_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    many_files(&root, 20_000);
    let (_server, client, id) = start(&root).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        let (status, body) = start_search(&client, &id, "foo", default_options()).await;
        assert_eq!(status, 200, "{body}");
        ids.push(body["search_id"].as_str().unwrap().to_owned());
    }
    let (status, body) = start_search(&client, &id, "foo", default_options()).await;
    assert_eq!(status, 429, "the fifth start: {body}");
    assert_eq!(body["code"], "rate_limited");
    // Cancel one; once it has finished, a new start is accepted.
    let (status, _) = client.post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": ids[0] })).await;
    assert_eq!(status, 200);
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let (status, _) = start_search(&client, &id, "foo", default_options()).await;
        if status == 200 {
            break;
        }
        assert_eq!(status, 429);
        assert!(tokio::time::Instant::now() < deadline, "no slot freed within {WAIT:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for search in &ids[1..] {
        client.post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": search })).await;
    }
}

#[tokio::test]
async fn cancel_stops_the_stream_after_the_first_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    many_files(&root, 20_000);
    let (server, client, id) = start(&root).await;
    let mut ws = stream_for(&server, &client).await;
    let (status, body) = start_search(&client, &id, "foo", default_options()).await;
    assert_eq!(status, 200, "{body}");
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    // Wait for the first batch, then cancel.
    loop {
        let frame = next_frame(&mut ws, WAIT).await.expect("a batch");
        if search_event(&frame, &search_id).is_some_and(|e| e["type"] == "batch") {
            break;
        }
    }
    let (status, body) =
        client.post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": search_id })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true);
    // Everything after the cancel: the stream must end with `done` truncated, and no batch may follow it.
    let mut seen_done = false;
    let mut batch_after_done = false;
    let deadline = tokio::time::Instant::now() + WAIT;
    while !seen_done {
        assert!(tokio::time::Instant::now() < deadline, "no done event after cancel");
        let frame = next_frame(&mut ws, WAIT).await.expect("stream open");
        if let Some(ev) = search_event(&frame, &search_id) {
            if seen_done && ev["type"] == "batch" {
                batch_after_done = true;
            }
            if ev["type"] == "done" {
                assert_eq!(ev["data"]["truncated"], true, "{ev}");
                seen_done = true;
            }
        }
    }
    assert!(!batch_after_done);
}

#[tokio::test]
async fn cancel_of_unknown_or_finished_id_is_ack() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "foo\n").unwrap();
    let (server, client, id) = start(&root).await;
    let (status, body) = client
        .post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": "00000000000000000000000000000000" }))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true);
    // A finished search gives the same answer.
    let mut ws = stream_for(&server, &client).await;
    let (_, body) = start_search(&client, &id, "foo", default_options()).await;
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    collect_search(&mut ws, &search_id).await;
    let (status, body) =
        client.post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": search_id })).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
}

#[tokio::test]
async fn query_longer_than_512_chars_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    let (_server, client, id) = start(&root).await;
    let long = "a".repeat(513);
    let (status, body) = start_search(&client, &id, &long, default_options()).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "bad_request");
    let ok = "a".repeat(512);
    let (status, body) = start_search(&client, &id, &ok, default_options()).await;
    assert_eq!(status, 200, "512 characters is allowed: {body}");
    let (status, body) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": id, "query": long, "limit": 5 })).await;
    assert_eq!(status, 400, "the finder shares the cap: {body}");
}

#[tokio::test]
async fn other_session_receives_no_search_events() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "foo\n").unwrap();
    let (server, client, id) = start(&root).await;
    let other = Client::pair(&server).await;
    let mut owner_ws = stream_for(&server, &client).await;
    let mut other_ws = stream_for(&server, &other).await;
    let (_, body) = start_search(&client, &id, "foo", default_options()).await;
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    // The owner receives the search.
    let owner_events = collect_search(&mut owner_ws, &search_id).await;
    assert!(owner_events.iter().any(|e| e["type"] == "done"));
    // The other session must see nothing of that search within one second.
    let quiet_until = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(frame)) = tokio::time::timeout_at(quiet_until, next_frame(&mut other_ws, WAIT)).await {
        assert!(
            search_event(&frame, &search_id).is_none(),
            "the other session received a search event: {frame}"
        );
    }
}

#[tokio::test]
async fn foreign_or_unknown_project_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    let (_server, client, _id) = start(&root).await;
    // A project identifier that is not registered is 404, and a malformed one is 400.
    let (status, body) = start_search(&client, "not-a-project", "foo", default_options()).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = start_search(&client, "../etc", "foo", default_options()).await;
    assert_eq!(status, 400, "{body}");
    let (status, body) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": "nope", "query": "a", "limit": 1 })).await;
    assert_eq!(status, 404, "{body}");
}

#[tokio::test]
async fn option_bounds_are_enforced() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    let (_server, client, id) = start(&root).await;
    let mut opts = default_options();
    opts["max_results"] = json!(0);
    let (status, body) = start_search(&client, &id, "foo", opts).await;
    assert_eq!(status, 400, "max_results 0: {body}");
    let mut opts = default_options();
    opts["max_results"] = json!(100_001);
    let (status, body) = start_search(&client, &id, "foo", opts).await;
    assert_eq!(status, 400, "max_results above the cap: {body}");
    let mut opts = default_options();
    opts["max_file_bytes"] = json!(10 * 1024 * 1024 + 1);
    let (status, body) = start_search(&client, &id, "foo", opts).await;
    assert_eq!(status, 400, "max_file_bytes above the cap: {body}");
    let mut opts = default_options();
    opts["include"] = json!(["*.rs"]);
    let (status, body) = start_search(&client, &id, "foo", opts).await;
    assert_eq!(status, 422, "path filters are not supported yet: {body}");
    let (status, body) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": id, "query": "a", "limit": 1000 })).await;
    assert_eq!(status, 200, "{body}");
    assert!(body["matches"].as_array().unwrap().len() <= 100, "{body}");
}

#[tokio::test]
async fn unauthenticated_stream_and_routes_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    let (server, _client, id) = start(&root).await;
    // No cookie: the upgrade is refused before any socket opens.
    let request = server.ws_url().into_client_request().unwrap();
    assert!(tokio_tungstenite::connect_async(request).await.is_err(), "an unpaired stream must not open");
    // No cookie on a search route: 401.
    let http = reqwest::Client::new();
    let resp = http
        .post(format!("http://{}{}", server.addr, routes::SEARCH_CONTENT_START))
        .json(&json!({ "root": id, "query": "foo", "options": default_options() }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn hostile_regex_fails_and_the_server_stays_responsive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "foo\n").unwrap();
    let (server, client, id) = start(&root).await;
    let mut ws = stream_for(&server, &client).await;
    let mut opts = default_options();
    opts["regex"] = json!(true);
    // A counted repetition whose compiled program exceeds the 10 MiB size limit.
    let (status, body) = start_search(&client, &id, "(a{1000}){1000}", opts).await;
    assert_eq!(status, 200, "the start is accepted; the failure arrives on the stream: {body}");
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    let events = collect_search(&mut ws, &search_id).await;
    assert_eq!(events.last().unwrap()["type"], "failed", "{events:?}");
    assert!(!events.iter().any(|e| e["type"] == "done"), "a failed search sends no done");
    let (status, _) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": id, "query": "a", "limit": 1 })).await;
    assert_eq!(status, 200, "the server still answers after the hostile regex");
}

#[tokio::test]
async fn foreign_session_cannot_cancel_a_search() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    many_files(&root, 20_000);
    let (server, client, id) = start(&root).await;
    let other = Client::pair(&server).await;
    let mut ws = stream_for(&server, &client).await;
    let mut opts = default_options();
    opts["max_results"] = json!(100_000);
    let (status, body) = start_search(&client, &id, "foo", opts).await;
    assert_eq!(status, 200, "{body}");
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    // The other session asks to cancel the owner's search; the answer is Ack and reveals nothing.
    let (status, body) =
        other.post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": search_id })).await;
    assert_eq!(status, 200, "{body}");
    let events = collect_search(&mut ws, &search_id).await;
    let done = events.last().unwrap();
    assert_eq!(done["type"], "done", "{events:?}");
    assert_eq!(done["data"]["truncated"], false, "a foreign cancel must not stop the search");
    let matches: usize = events
        .iter()
        .filter(|e| e["type"] == "batch")
        .map(|e| e["data"]["matches"].as_array().unwrap().len())
        .sum();
    assert_eq!(matches, 20_000);
}
