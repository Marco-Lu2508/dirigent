//! ED28 acceptance tests: the editor and search API end to end, through the real router, pairing and CSRF.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dirigent_protocol::routes;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Longest a frame may take in a test that expects one.
const WAIT: Duration = Duration::from_secs(20);

/// Synthetic PNG: the signature and filler bytes.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic";

/// Secret text outside the project root: it must never appear in any response body.
const OUTSIDE: &str = "OUTSIDE-SECRET";

/// The 14 editor and search routes under test. The flag is true for the two GET routes (preview and download).
const ROUTES: [(&str, bool); 14] = [
    (routes::FILES_LIST, false),
    (routes::FILES_STAT, false),
    (routes::FILES_OPEN, false),
    (routes::FILES_PREVIEW, true),
    (routes::FILES_MARKDOWN, false),
    (routes::FILES_OFFICE, false),
    (routes::FILES_DOWNLOAD, true),
    (routes::FILES_SAVE, false),
    (routes::FILES_HIGHLIGHT, false),
    (routes::SEARCH_FILES, false),
    (routes::SEARCH_CONTENT_START, false),
    (routes::SEARCH_CONTENT_CANCEL, false),
    (routes::SEARCH_INDEX_STATUS, false),
    (routes::SEARCH_INDEX_REBUILD, false),
];

/// The file routes that take a `root` and a `path` (POST body or GET query).
const PATH_ROUTES: [(&str, bool); 8] = [
    (routes::FILES_LIST, false),
    (routes::FILES_STAT, false),
    (routes::FILES_OPEN, false),
    (routes::FILES_PREVIEW, true),
    (routes::FILES_MARKDOWN, false),
    (routes::FILES_DOWNLOAD, true),
    (routes::FILES_SAVE, false),
    (routes::FILES_HIGHLIGHT, false),
];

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

/// Builds the fixture project: `src/a.rs`, `mix/{a.rs,img.png}`, a symlink out of the root, and `outside/`.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("mix")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    fs::write(root.join("mix/a.rs"), "x\n").unwrap();
    fs::write(root.join("mix/img.png"), PNG).unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), format!("{OUTSIDE}\n")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("link.txt")).unwrap();
    (tmp, root)
}

/// Percent-encodes every byte outside the unreserved set and `/`, so that a query value reaches the server as sent.
fn encode(value: &str) -> String {
    use std::fmt::Write as _;
    value.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

/// GET with the session cookie of `client`; returns the status and the raw bytes.
async fn get_with_query(client: &Client, route: &str, root: &str, path: &str) -> (u16, Vec<u8>) {
    let url = format!("{}{route}?root={}&path={}", client.base, encode(root), encode(path));
    let resp = client.http.get(url).send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.bytes().await.unwrap().to_vec())
}

/// Sends one file request of `route` with `path`, POST body or GET query as the route requires. Returns the status
/// and the raw body.
async fn path_request(client: &Client, route: &str, is_get: bool, root: &str, path: &str) -> (u16, Vec<u8>) {
    if is_get {
        return get_with_query(client, route, root, path).await;
    }
    let body = match route {
        routes::FILES_SAVE => {
            json!({ "root": root, "path": path, "text": "x\n", "expected": {"size": 0, "modified_ms": 0, "sha256_hex": ""}, "line_ending": "lf" })
        }
        routes::FILES_HIGHLIGHT => json!({ "root": root, "path": path, "from_line": 0, "to_line": 1 }),
        _ => json!({ "root": root, "path": path }),
    };
    let (status, value) = client.post_json(route, &body).await;
    (status, value.to_string().into_bytes())
}

/// Opens an event stream with the session cookie of `client` and sends `resume` at the hello sequence.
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

/// Test 1: the full editor flow. Open, save with the returned version, save with a stale version, search files, run a
/// content search, preview and download an image, and cancel a finished search.
#[tokio::test]
async fn full_editor_flow_round_trips_through_the_api() {
    let (_tmp, root) = fixture();
    let (server, client, id) = start(&root).await;

    // Open returns the bytes and the version.
    let (status, opened) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": id, "path": "src/a.rs" })).await;
    assert_eq!(status, 200, "{opened}");
    assert_eq!(opened["text"], "fn a() {}\nfn b() {}\n");
    let original = opened["snapshot"]["version"].clone();

    // Save with the version the client read: the on-disk bytes equal the text sent.
    let save = json!({
        "root": id, "path": "src/a.rs", "text": "fn c() {}\n",
        "expected": original, "line_ending": "lf",
    });
    let (status, saved) = client.post_json(routes::FILES_SAVE, &save).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(
        fs::read(root.join("src/a.rs")).unwrap(),
        b"fn c() {}\n",
        "the bytes on disk are the text sent"
    );

    // Save again with the stale version: 409, the file keeps the first save.
    let stale = json!({
        "root": id, "path": "src/a.rs", "text": "lost\n",
        "expected": original, "line_ending": "lf",
    });
    let (status, body) = client.post_json(routes::FILES_SAVE, &stale).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "conflict");
    assert_eq!(fs::read(root.join("src/a.rs")).unwrap(), b"fn c() {}\n");

    // Fuzzy file search finds the file by its name.
    let (status, body) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": id, "query": "a.rs", "limit": 10 })).await;
    assert_eq!(status, 200, "{body}");
    let found = body["matches"].as_array().unwrap();
    assert!(found.iter().any(|m| m["path"] == "src/a.rs"), "src/a.rs is among the matches: {body}");

    // Content search streams batches, then done, on the session's event stream.
    let mut ws = stream_for(&server, &client).await;
    let (status, body) = client
        .post_json(
            routes::SEARCH_CONTENT_START,
            &json!({ "root": id, "query": "fn c", "options": serde_json::to_value(dirigent_types::SearchOptions::default()).unwrap() }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let search_id = body["search_id"].as_str().unwrap().to_owned();
    let events = collect_search(&mut ws, &search_id).await;
    let hits: usize = events
        .iter()
        .filter(|e| e["type"] == "batch")
        .map(|e| e["data"]["matches"].as_array().unwrap().len())
        .sum();
    assert_eq!(hits, 1, "one line of src/a.rs holds `fn c`: {events:?}");
    assert_eq!(events.last().unwrap()["type"], "done");

    // Preview and download of an image return the bytes on disk.
    let (status, bytes) = get_with_query(&client, routes::FILES_PREVIEW, &id, "mix/img.png").await;
    assert_eq!(status, 200);
    assert_eq!(bytes, PNG, "preview bytes");
    let (status, bytes) = get_with_query(&client, routes::FILES_DOWNLOAD, &id, "mix/img.png").await;
    assert_eq!(status, 200);
    assert_eq!(bytes, PNG, "download bytes");

    // Cancelling a finished search is an acknowledged no-op.
    let (status, body) =
        client.post_json(routes::SEARCH_CONTENT_CANCEL, &json!({ "search_id": search_id })).await;
    assert_eq!((status, body["ok"].as_bool()), (200, Some(true)), "{body}");
}

/// Test 2: a POST to each editor route without the CSRF header gives 403; GET preview and download need no header and
/// give 200 with the session.
#[tokio::test]
async fn csrf_matrix_refuses_every_post_without_the_header() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    for (route, is_get) in ROUTES {
        if is_get {
            let (status, _) = get_with_query(&client, route, &id, "mix/img.png").await;
            assert_eq!(status, 200, "GET {route} with a valid session needs no CSRF header");
        } else {
            let resp = client
                .http
                .post(format!("{}{route}", client.base))
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body("{}")
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status().as_u16(), 403, "POST {route} without the CSRF header");
        }
    }
}

/// Test 3: traversal, absolute paths, NUL bytes and an outside symlink are refused by every path route, with no
/// outside content in any body and never a 200.
#[tokio::test]
async fn traversal_matrix_is_refused_by_every_path_route() {
    let (_tmp, root) = fixture();
    let (_server, client, id) = start(&root).await;
    let inputs = ["..", "%2e%2e/x", "/etc/passwd", "src/\0a.rs", "link.txt"];
    for (route, is_get) in PATH_ROUTES {
        for input in inputs {
            let (status, body) = path_request(&client, route, is_get, &id, input).await;
            let text = String::from_utf8_lossy(&body);
            assert!(matches!(status, 400 | 404), "{route} with {input:?} gave {status}: {text}");
            assert!(!text.contains(OUTSIDE), "{route} with {input:?} leaked outside content: {text}");
        }
    }
}

/// Test 4: each of the 14 routes without the session cookie gives 401.
#[tokio::test]
async fn every_route_without_a_session_gives_401() {
    let (_tmp, root) = fixture();
    let (server, _client, id) = start(&root).await;
    let anonymous = reqwest::Client::new();
    for (route, is_get) in ROUTES {
        let url = format!("http://{}{route}?root={id}&path=mix/img.png", server.addr);
        let resp = if is_get {
            anonymous.get(url).send().await.unwrap()
        } else {
            anonymous
                .post(format!("http://{}{route}", server.addr))
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(dirigent_protocol::CSRF_HEADER, "anything")
                .body("{}")
                .send()
                .await
                .unwrap()
        };
        assert_eq!(resp.status().as_u16(), 401, "{route} without a cookie");
    }
}

/// Test 5: the file routes gate on the project root, so an id that is not a registered project is 404 not 200.
#[tokio::test]
async fn unknown_project_is_refused_on_the_file_routes() {
    let (_tmp, root) = fixture();
    let (_server, client, _id) = start(&root).await;
    let (status, body) =
        client.post_json(routes::FILES_OPEN, &json!({ "root": "not-a-project", "path": "src/a.rs" })).await;
    assert_eq!(status, 404, "{body}");
    let (status, _) = get_with_query(&client, routes::FILES_DOWNLOAD, "not-a-project", "mix/img.png").await;
    assert_eq!(status, 404);
}
