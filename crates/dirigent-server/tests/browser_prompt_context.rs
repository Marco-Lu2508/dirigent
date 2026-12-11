//! Acceptance tests 2 and 3 of PB9: the next prompt of an agent session carries the pending annotation, and the
//! annotation is cleared once that prompt was sent. The browser is the fake `DevTools` endpoint; the agent is the
//! recording mock, so the test reads the context the agent really received.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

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
use serde_json::{Value, json};
use support::mock::{MockDriver, Recorder};

const TOKEN: &str = "test-token-for-prompt-context";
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

struct Rig {
    base: String,
    cookie: String,
    csrf: String,
    prompts: Recorder<dirigent_types::PromptInput>,
    _dir: tempfile::TempDir,
}

/// A server with the fake browser and the recording mock agent, paired, with one live agent session.
async fn start(fake: &FakeCdp) -> (Rig, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut config = ServerConfig::new(dir.path().to_path_buf());
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    config.history_enabled = false;
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    let driver = MockDriver::new("mock", true);
    let prompts = driver.prompts();
    let browser = BrowserService::connect_to(
        &fake.url(),
        UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
        4,
    )
    .await
    .expect("connect");
    let state = AppState::new_with_browser(config, store, vec![driver.arc()], Some(Arc::new(browser)));
    let router = build_app(state);
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    let base = format!("http://{addr}");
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
    let rig = Rig { base, cookie, csrf, prompts, _dir: dir };
    let (status, created) = post(&rig, routes::CREATE_SESSION, &json!({"agent_id": "mock"})).await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("session id").to_owned();
    (rig, id)
}

async fn post(rig: &Rig, path: &str, body: &Value) -> (u16, Value) {
    let resp = reqwest::Client::new()
        .post(format!("{}{path}", rig.base))
        .header(reqwest::header::COOKIE, &rig.cookie)
        .header(CSRF_HEADER, &rig.csrf)
        .json(body)
        .send()
        .await
        .expect("post");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Sends a prompt, retrying while the previous turn still runs (409), and returns once the agent has recorded it.
async fn prompt(rig: &Rig, session: &str, text: &str) {
    let before = rig.prompts.snapshot().len();
    for _ in 0..200 {
        let (status, body) = post(rig, routes::PROMPT, &json!({"session_id": session, "text": text})).await;
        if status == 200 {
            break;
        }
        assert_eq!(status, 409, "only a running turn may refuse a prompt: {body}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    for _ in 0..200 {
        if rig.prompts.snapshot().len() > before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the agent never received the prompt {text:?}");
}

/// Test 2 and test 3: the first prompt carries the annotation's selector, text and note as context; the second prompt
/// carries none, because the first prompt cleared it.
#[tokio::test]
async fn annotation_reaches_the_next_prompt_and_is_cleared_after_it() {
    let fake = fake();
    let (rig, session) = start(&fake).await;
    let (status, tab) = post(&rig, routes::BROWSER_TABS, &json!({"url": PUBLIC_URL})).await;
    assert_eq!(status, 200, "{tab}");
    let tab = tab["tab"].as_str().expect("tab id").to_owned();
    let path = routes::BROWSER_ANNOTATE.replace("{tab}", &tab);
    let body =
        json!({"x": 10.0, "y": 20.0, "w": 100.0, "h": 40.0, "note": "make it bigger", "session_id": session});
    let (status, reply) = post(&rig, &path, &body).await;
    assert_eq!(status, 200, "{reply}");

    prompt(&rig, &session, "first").await;
    let first = rig.prompts.snapshot().last().cloned().expect("first prompt");
    let context = first.context.expect("the first prompt carries the annotation as context");
    assert!(context.contains("buy-btn"), "selector missing: {context}");
    assert!(context.contains("Buy now"), "text missing: {context}");
    assert!(context.contains("make it bigger"), "note missing: {context}");
    assert_eq!(first.text, "first", "the typed text stays what the user typed");

    prompt(&rig, &session, "second").await;
    let second = rig.prompts.snapshot().last().cloned().expect("second prompt");
    assert_eq!(second.context, None, "the annotation was cleared by the first prompt: {:?}", second.context);
}
