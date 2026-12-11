//! Acceptance tests of PB6: the browser routes, the CSRF and pairing guard, the error mapping and the audit rows.
//! Every browser call goes through the fake `DevTools` endpoint of `dirigent-browser`'s test kit; no Chromium runs.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, Once, OnceLock};

use dirigent_browser::BrowserService;
use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Reply};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::auth::sha256_hex;
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use serde_json::{Value, json};
use tracing_subscriber::fmt::MakeWriter;

/// The access token every test server is paired with.
const TOKEN: &str = "test-token-for-browser-routes";
/// Public IP literal: the policy resolves it without DNS, so the tests never touch the network.
const PUBLIC_URL: &str = "https://93.184.216.34/";
/// Blocked by the address policy (cloud metadata endpoint).
const METADATA_URL: &str = "http://169.254.169.254/";
/// Characters of the client hash written to the audit rows.
const CLIENT_PREFIX_CHARS: usize = 12;

/// Scripted answers of the fake: target creation, attach, navigation and the page state read.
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

/// A fake with the methods of the tab code scripted.
fn fake() -> FakeCdp {
    let fake = FakeCdp::start();
    fake.script("Target.createTarget", target_created);
    fake.script("Target.attachToTarget", target_attached);
    fake.script("Target.closeTarget", empty);
    fake.script("Page.navigate", empty);
    fake.script("Input.dispatchMouseEvent", empty);
    fake.script("Input.insertText", empty);
    fake.script("Input.dispatchKeyEvent", empty);
    fake.script("Runtime.evaluate", page_state);
    fake
}

/// Starts a server with the given browser service (or none) and returns its base URL and its data directory.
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

/// A paired client: its session cookie, its CSRF token and the hash prefix its audit rows carry.
struct Paired {
    cookie: String,
    csrf: String,
    client: String,
}

/// Pairs with the server and fetches the CSRF token through `bootstrap`.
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
    let raw = cookie.trim_start_matches("dirigent_session=").to_owned();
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
    let client = sha256_hex(&raw).chars().take(CLIENT_PREFIX_CHARS).collect();
    Paired { cookie, csrf, client }
}

/// POSTs a JSON body with an optional cookie and an optional CSRF header; returns status and parsed body.
async fn post(
    base: &str,
    path: &str,
    cookie: Option<&str>,
    csrf: Option<&str>,
    body: &Value,
) -> (u16, Value) {
    let mut req = reqwest::Client::new().post(format!("{base}{path}")).json(body);
    if let Some(cookie) = cookie {
        req = req.header(reqwest::header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf {
        req = req.header(CSRF_HEADER, csrf);
    }
    let resp = req.send().await.expect("post");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Browser service connected to a fresh fake.
async fn service(fake: &FakeCdp) -> Arc<BrowserService> {
    Arc::new(
        BrowserService::connect_to(
            &fake.url(),
            UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
            4,
        )
        .await
        .expect("connect"),
    )
}

/// Every audit line the process writes, as JSON lines. Installed once; each test filters by its own client prefix.
static AUDIT: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();
static INSTALL: Once = Once::new();

struct Buffer;

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        AUDIT.get_or_init(|| Mutex::new(Vec::new())).lock().expect("audit").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Maker;

impl<'a> MakeWriter<'a> for Maker {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Buffer {
        Buffer
    }
}

/// Installs the global JSON subscriber once. Server tasks log from their own threads, so a thread-local one misses rows.
fn capture_audit() {
    INSTALL.call_once(|| {
        let subscriber =
            tracing_subscriber::fmt().json().with_writer(Maker).with_max_level(tracing::Level::INFO).finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

/// The `browser.tab.open` audit rows written for one client prefix.
fn open_rows(client: &str) -> usize {
    let raw = AUDIT.get_or_init(|| Mutex::new(Vec::new())).lock().expect("audit").clone();
    String::from_utf8_lossy(&raw)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| {
            entry["target"] == "audit"
                && entry["fields"]["op"] == "browser.tab.open"
                && entry["fields"]["client"] == client
        })
        .count()
}

/// Test 1: a valid open with cookie and CSRF returns 200 and a tab id; the fake sees the target being created.
#[tokio::test]
async fn open_with_cookie_and_csrf_returns_tab() {
    let fake = fake();
    let (base, _dir) = start(Some(service(&fake).await)).await;
    let paired = pair(&base).await;
    let (status, body) = post(
        &base,
        routes::BROWSER_TABS,
        Some(&paired.cookie),
        Some(&paired.csrf),
        &json!({"url": PUBLIC_URL}),
    )
    .await;
    assert_eq!(status, 200, "body: {body}");
    assert!(body["tab"].as_str().is_some_and(|t| !t.is_empty()), "body: {body}");
    assert!(fake.received().iter().any(|(m, _)| m == "Target.createTarget"));
}

/// Test 2: the same request without the CSRF header is 403 and creates no target.
#[tokio::test]
async fn open_without_csrf_is_forbidden_and_creates_nothing() {
    let fake = fake();
    let (base, _dir) = start(Some(service(&fake).await)).await;
    let paired = pair(&base).await;
    let (status, _) =
        post(&base, routes::BROWSER_TABS, Some(&paired.cookie), None, &json!({"url": PUBLIC_URL})).await;
    assert_eq!(status, 403);
    assert!(fake.received().iter().all(|(m, _)| m != "Target.createTarget"));
}

/// Test 3: a metadata address is refused with 403 `blocked_url`.
#[tokio::test]
async fn blocked_url_is_403() {
    let fake = fake();
    let (base, _dir) = start(Some(service(&fake).await)).await;
    let paired = pair(&base).await;
    let (status, body) = post(
        &base,
        routes::BROWSER_TABS,
        Some(&paired.cookie),
        Some(&paired.csrf),
        &json!({"url": METADATA_URL}),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "blocked_url", "body: {body}");
}

/// Test 4: without a browser service every browser route answers 503 `browser_unavailable`.
#[tokio::test]
async fn no_browser_is_503_on_every_route() {
    let (base, _dir) = start(None).await;
    let paired = pair(&base).await;
    let cases = [
        (routes::BROWSER_TABS, json!({"url": PUBLIC_URL})),
        (routes::BROWSER_TAB_ACTION, json!({"kind": "scroll", "dy": 1})),
        (routes::BROWSER_TAB_CLOSE, json!({})),
        (routes::BROWSER_TAKEOVER, json!({"session": "agent-1", "on": true})),
    ];
    for (path, body) in cases {
        let path = path.replace("{tab}", "tab-1");
        let (status, reply) = post(&base, &path, Some(&paired.cookie), Some(&paired.csrf), &body).await;
        assert_eq!(status, 503, "{path}: {reply}");
        assert_eq!(reply["code"], "browser_unavailable", "{path}: {reply}");
    }
}

/// Test 5: a request with no paired cookie is 401.
#[tokio::test]
async fn unpaired_request_is_401() {
    let fake = fake();
    let (base, _dir) = start(Some(service(&fake).await)).await;
    let paired = pair(&base).await;
    let (status, _) =
        post(&base, routes::BROWSER_TABS, None, Some(&paired.csrf), &json!({"url": PUBLIC_URL})).await;
    assert_eq!(status, 401);
}

/// Test 6: one `browser.tab.open` audit row per successful open, none for a blocked one.
#[tokio::test]
async fn audit_has_one_row_per_successful_open() {
    capture_audit();
    let fake = fake();
    let (base, _dir) = start(Some(service(&fake).await)).await;
    let paired = pair(&base).await;
    let ok = post(
        &base,
        routes::BROWSER_TABS,
        Some(&paired.cookie),
        Some(&paired.csrf),
        &json!({"url": PUBLIC_URL}),
    )
    .await;
    assert_eq!(ok.0, 200);
    let blocked = post(
        &base,
        routes::BROWSER_TABS,
        Some(&paired.cookie),
        Some(&paired.csrf),
        &json!({"url": METADATA_URL}),
    )
    .await;
    assert_eq!(blocked.0, 403);
    assert_eq!(open_rows(&paired.client), 1);
}
