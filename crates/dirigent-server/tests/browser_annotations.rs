//! Acceptance tests of the annotation route (P4 PB9): the CSRF and pairing guard, the status codes of the validation and
//! the pending cap. Every browser call goes through the fake `DevTools` endpoint; no Chromium runs.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]

use std::net::SocketAddr;
use std::sync::Arc;

use dirigent_browser::BrowserService;
use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Reply};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::sessions::now_ms;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use dirigent_types::{AgentId, SessionId, SessionInfo, SessionState};
use serde_json::{Value, json};

const TOKEN: &str = "test-token-for-annotations";
const PUBLIC_URL: &str = "https://93.184.216.34/";

fn reply_for(value: Value) -> Reply {
    Reply::Result(value)
}

/// A fake with the tab code and the annotation methods scripted, answering for one button with id `buy-btn`.
fn fake() -> FakeCdp {
    let fake = FakeCdp::start();
    fake.script("Target.createTarget", |_| reply_for(json!({"targetId": "target-1"})));
    fake.script("Target.attachToTarget", |_| reply_for(json!({"sessionId": "cdp-1"})));
    fake.script("Target.closeTarget", |_| reply_for(json!({})));
    fake.script("Page.navigate", |_| reply_for(json!({})));
    fake.script("Runtime.evaluate", |_| reply_for(json!({"result": {"value": [800, 600]}})));
    fake.script("DOM.getNodeForLocation", |_| reply_for(json!({"backendNodeId": 7})));
    fake.script("DOM.resolveNode", |_| reply_for(json!({"object": {"objectId": "obj-1"}})));
    fake.script("Runtime.callFunctionOn", |_| {
        reply_for(json!({"result": {"value": {"selector": "#buy-btn", "text": "Buy now"}}}))
    });
    fake
}

/// Starts a server with a browser service connected to `fake` and returns its base URL and data directory.
async fn start(fake: &FakeCdp) -> (String, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut config = ServerConfig::new(dir.path().to_path_buf());
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    config.history_enabled = false;
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    let now = now_ms();
    store
        .insert_session(&SessionInfo {
            id: SessionId::new("agent-1"),
            agent_id: AgentId::new("mock"),
            title: "agent 1".to_owned(),
            cwd: "/".to_owned(),
            state: SessionState::Idle,
            created_at_ms: now,
            updated_at_ms: now,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        })
        .expect("session");
    let browser = BrowserService::connect_to(
        &fake.url(),
        UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
        4,
    )
    .await
    .expect("connect");
    let state = AppState::new_with_browser(config, store, Vec::new(), Some(Arc::new(browser)));
    let router = build_app(state);
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    (format!("http://{addr}"), dir)
}

/// Pairs with the server and returns the session cookie and the CSRF token.
async fn pair(base: &str) -> (String, String) {
    let http = reqwest::Client::new();
    let resp = http
        .post(format!("{base}{}", routes::PAIR))
        .json(&json!({"token": TOKEN}))
        .send()
        .await
        .expect("pair");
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
    (cookie, csrf)
}

/// POSTs a JSON body with a cookie and a CSRF header; returns the status and the parsed body.
async fn post(base: &str, path: &str, cookie: &str, csrf: Option<&str>, body: &Value) -> (u16, Value) {
    let mut req = reqwest::Client::new()
        .post(format!("{base}{path}"))
        .header(reqwest::header::COOKIE, cookie)
        .json(body);
    if let Some(csrf) = csrf {
        req = req.header(CSRF_HEADER, csrf);
    }
    let resp = req.send().await.expect("post");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Opens a tab for the paired client and returns its id.
async fn open_tab(base: &str, cookie: &str, csrf: &str) -> String {
    let (status, body) =
        post(base, routes::BROWSER_TABS, cookie, Some(csrf), &json!({"url": PUBLIC_URL})).await;
    assert_eq!(status, 200, "opening a tab must succeed");
    body["tab"].as_str().expect("tab id").to_owned()
}

fn annotate_path(tab: &str) -> String {
    routes::BROWSER_ANNOTATE.replace("{tab}", tab)
}

/// The annotate body for the agent session `agent-1`, which `start` stores.
fn body(note: &str) -> Value {
    json!({"x": 10.0, "y": 20.0, "w": 100.0, "h": 40.0, "note": note, "session_id": "agent-1"})
}

#[tokio::test]
async fn annotate_returns_the_annotation_with_selector_and_text() {
    let fake = fake();
    let (base, _dir) = start(&fake).await;
    let (cookie, csrf) = pair(&base).await;
    let tab = open_tab(&base, &cookie, &csrf).await;
    let (status, reply) =
        post(&base, &annotate_path(&tab), &cookie, Some(&csrf), &body("make it bigger")).await;
    assert_eq!(status, 200);
    assert_eq!(reply["selector"], "#buy-btn");
    assert_eq!(reply["text"], "Buy now");
    assert_eq!(reply["note"], "make it bigger");
}

#[tokio::test]
async fn annotate_without_csrf_is_forbidden() {
    let fake = fake();
    let (base, _dir) = start(&fake).await;
    let (cookie, csrf) = pair(&base).await;
    let tab = open_tab(&base, &cookie, &csrf).await;
    let (status, _) = post(&base, &annotate_path(&tab), &cookie, None, &body("note")).await;
    assert_eq!(status, 403);
    assert!(
        !fake.received().iter().any(|(m, _)| m == "DOM.getNodeForLocation"),
        "a refused request must not reach the browser"
    );
}

#[tokio::test]
async fn note_with_nul_is_400() {
    let fake = fake();
    let (base, _dir) = start(&fake).await;
    let (cookie, csrf) = pair(&base).await;
    let tab = open_tab(&base, &cookie, &csrf).await;
    let (status, reply) = post(&base, &annotate_path(&tab), &cookie, Some(&csrf), &body("a\u{0}b")).await;
    assert_eq!(status, 400);
    assert_eq!(reply["code"], "invalid");
}

#[tokio::test]
async fn note_of_2001_characters_is_400() {
    let fake = fake();
    let (base, _dir) = start(&fake).await;
    let (cookie, csrf) = pair(&base).await;
    let tab = open_tab(&base, &cookie, &csrf).await;
    let long = "a".repeat(2_001);
    let (status, _) = post(&base, &annotate_path(&tab), &cookie, Some(&csrf), &body(&long)).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn fifty_first_pending_annotation_is_429() {
    let fake = fake();
    let (base, _dir) = start(&fake).await;
    let (cookie, csrf) = pair(&base).await;
    let tab = open_tab(&base, &cookie, &csrf).await;
    for _ in 0..50 {
        let (status, _) = post(&base, &annotate_path(&tab), &cookie, Some(&csrf), &body("note")).await;
        assert_eq!(status, 200);
    }
    let (status, reply) = post(&base, &annotate_path(&tab), &cookie, Some(&csrf), &body("note")).await;
    assert_eq!(status, 429);
    assert_eq!(reply["code"], "annotation_limit");
}

#[tokio::test]
async fn annotate_for_unknown_agent_session_is_404_and_reads_nothing() {
    let fake = fake();
    let (base, _dir) = start(&fake).await;
    let (cookie, csrf) = pair(&base).await;
    let tab = open_tab(&base, &cookie, &csrf).await;
    let mut unknown = body("note");
    unknown["session_id"] = json!("no-such-session");
    let (status, reply) = post(&base, &annotate_path(&tab), &cookie, Some(&csrf), &unknown).await;
    assert_eq!(status, 404);
    assert_eq!(reply["code"], "unknown_session");
    assert!(
        !fake.received().iter().any(|(m, _)| m == "DOM.getNodeForLocation"),
        "an unknown agent session must not reach the browser"
    );
}
