//! Acceptance tests of PB7 on the server: the frame subscription over the event WebSocket, the owner check and the route
//! list. The browser is the fake `DevTools` endpoint of `dirigent-browser`'s test kit; no Chromium runs.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use dirigent_browser::BrowserService;
use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Reply};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "test-token-for-browser-stream";
const PUBLIC_URL: &str = "https://93.184.216.34/";
const WAIT: Duration = Duration::from_secs(10);

fn target_created(_: Value) -> Reply {
    Reply::Result(json!({"targetId": "target-1"}))
}

fn target_attached(_: Value) -> Reply {
    Reply::Result(json!({"sessionId": "cdp-1"}))
}

fn empty(_: Value) -> Reply {
    Reply::Result(json!({}))
}

fn page_state(_: Value) -> Reply {
    Reply::Result(json!({"result": {"value": ["https://93.184.216.34/", "Example"]}}))
}

/// A fake with the tab and screencast methods scripted.
fn fake() -> FakeCdp {
    let fake = FakeCdp::start();
    fake.script("Target.createTarget", target_created);
    fake.script("Target.attachToTarget", target_attached);
    fake.script("Target.closeTarget", empty);
    fake.script("Page.navigate", empty);
    fake.script("Page.startScreencast", empty);
    fake.script("Page.screencastFrameAck", empty);
    fake.script("Runtime.evaluate", page_state);
    fake
}

/// Starts a server wired to `browser` and returns its base URL. The data directory lives as long as the test.
async fn start(browser: Option<Arc<BrowserService>>) -> (String, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut config = ServerConfig::new(dir.path().to_path_buf());
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    config.history_enabled = false;
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    let state = AppState::new_with_browser(config, store, Vec::new(), browser);
    let router = build_app(state);
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    (format!("http://{addr}"), dir)
}

/// A paired client: its session cookie and its CSRF token.
struct Paired {
    cookie: String,
    csrf: String,
}

async fn pair(base: &str) -> Paired {
    let http = reqwest::Client::new();
    let resp = http
        .post(format!("{base}{}", routes::PAIR))
        .json(&json!({"token": TOKEN}))
        .send()
        .await
        .expect("pair");
    assert_eq!(resp.status(), 200, "pairing with the right token must succeed");
    let cookie = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.split(';').next().filter(|p| p.starts_with("dirigent_session=")))
        .map(str::to_owned)
        .expect("session cookie");
    let boot: Value = http
        .post(format!("{base}{}", routes::BOOTSTRAP))
        .header(reqwest::header::COOKIE, &cookie)
        .json(&json!({}))
        .send()
        .await
        .expect("bootstrap")
        .json()
        .await
        .expect("bootstrap body");
    let csrf = boot["csrf_token"].as_str().expect("csrf token").to_owned();
    Paired { cookie, csrf }
}

/// Opens a tab for `who` through the real route and returns its id.
async fn open_tab(base: &str, who: &Paired) -> String {
    let resp = reqwest::Client::new()
        .post(format!("{base}{}", routes::BROWSER_TABS))
        .header(reqwest::header::COOKIE, &who.cookie)
        .header(CSRF_HEADER, &who.csrf)
        .json(&json!({"url": PUBLIC_URL}))
        .send()
        .await
        .expect("open");
    assert_eq!(resp.status(), 200, "open must succeed");
    let body: Value = resp.json().await.expect("open body");
    body["tab"].as_str().expect("tab id").to_owned()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Connects the event WebSocket as `who` and reads `hello`.
async fn connect(base: &str, who: &Paired) -> Ws {
    let url = format!("{}{}", base.replacen("http", "ws", 1), routes::EVENTS);
    let mut request = url.into_client_request().expect("request");
    request.headers_mut().insert("cookie", who.cookie.parse().expect("cookie header"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
    let hello = next_json(&mut ws).await;
    assert_eq!(hello["type"], "hello", "first frame is hello: {hello}");
    // The server waits up to 2 s for an optional `resume` after `hello` and drops other messages in that window, so
    // every test client sends one; `since` is the current sequence, so nothing is replayed.
    let since = hello["server_seq"].as_u64().expect("server_seq");
    ws.send(Message::Text(json!({"type": "resume", "since": since}).to_string().into()))
        .await
        .expect("resume");
    ws
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        let frame = tokio::time::timeout(WAIT, ws.next())
            .await
            .expect("frame within the wait")
            .expect("socket open")
            .expect("frame ok");
        if let Message::Text(text) = frame {
            return serde_json::from_str(text.as_str()).expect("json");
        }
    }
}

/// Reads frames until one of type `browser_frame` or `browser_error` arrives and returns it; `None` after `quiet`
/// without any such frame.
async fn next_browser(ws: &mut Ws, quiet: Duration) -> Option<Value> {
    loop {
        let Ok(frame) = tokio::time::timeout(quiet, next_json(ws)).await else {
            return None;
        };
        let kind = frame["type"].as_str().unwrap_or_default();
        if kind == "browser_frame" || kind == "browser_error" {
            return Some(frame);
        }
    }
}

fn frame_event(n: u64) -> Value {
    json!({
        "method": "Page.screencastFrame",
        "sessionId": "cdp-1",
        "params": {"data": "QUJD", "metadata": {"deviceWidth": 800, "deviceHeight": 600}, "sessionId": n},
    })
}

/// Test 4: the owner subscribed to tab A receives its frames; a second paired session gets `forbidden` and no frame.
#[tokio::test]
async fn owner_gets_frames_and_other_session_gets_none() {
    let fake = fake();
    let browser = Arc::new(
        BrowserService::connect_to(
            &fake.url(),
            UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
            4,
        )
        .await
        .expect("connect"),
    );
    let (base, _dir) = start(Some(browser)).await;
    let owner = pair(&base).await;
    let other = pair(&base).await;
    let tab = open_tab(&base, &owner).await;

    let mut owner_ws = connect(&base, &owner).await;
    owner_ws
        .send(Message::Text(json!({"type": "browser.subscribe", "tab": tab}).to_string().into()))
        .await
        .expect("send");
    let mut other_ws = connect(&base, &other).await;
    other_ws
        .send(Message::Text(json!({"type": "browser.subscribe", "tab": tab}).to_string().into()))
        .await
        .expect("send");

    let refused = next_browser(&mut other_ws, WAIT).await.expect("other gets an answer");
    assert_eq!(refused["type"], "browser_error");
    assert_eq!(refused["code"], "forbidden");

    fake.emit(frame_event(1));
    let got = next_browser(&mut owner_ws, WAIT).await.expect("owner gets the frame");
    assert_eq!(got["type"], "browser_frame");
    assert_eq!(got["frame"]["tab"], tab.as_str());
    assert!(
        next_browser(&mut other_ws, Duration::from_millis(300)).await.is_none(),
        "other session got a frame"
    );
}

/// Test 5: an unpaired client cannot open the event stream, so it can never subscribe and no frame reaches it.
#[tokio::test]
async fn unpaired_client_cannot_connect_or_subscribe() {
    let fake = fake();
    let browser = Arc::new(
        BrowserService::connect_to(
            &fake.url(),
            UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
            4,
        )
        .await
        .expect("connect"),
    );
    let (base, _dir) = start(Some(browser)).await;
    let url = format!("{}{}", base.replacen("http", "ws", 1), routes::EVENTS);
    let request = url.into_client_request().expect("request");
    let outcome = tokio_tungstenite::connect_async(request).await;
    assert!(outcome.is_err(), "an unpaired WebSocket upgrade must be refused");
    assert!(fake.received().iter().all(|(method, _)| method != "Page.startScreencast"));
}

/// Test 6: no route of the browser or event surface carries a frame path; the list of such patterns is empty.
#[test]
fn no_route_serves_frames() {
    let patterns = [
        routes::BROWSER_TABS,
        routes::BROWSER_TAB_ACTION,
        routes::BROWSER_TAB_CLOSE,
        routes::BROWSER_TAKEOVER,
        routes::EVENTS,
    ];
    let frame_routes: Vec<&str> = patterns.into_iter().filter(|p| p.contains("frame")).collect();
    assert!(frame_routes.is_empty(), "frame routes: {frame_routes:?}");
}
