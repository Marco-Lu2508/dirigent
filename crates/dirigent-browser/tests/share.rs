//! Acceptance tests of the page shares of the browser service (P4 PB10). Every test runs against the fake CDP of PB2;
//! no Chromium and no network are used.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use dirigent_browser::share::{MAX_PENDING_SHARES, SNAPSHOT_LIMIT, render_share};
use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Handler, Reply};
use dirigent_browser::{BrowserError, BrowserService};
use dirigent_types::{ConsoleError, PageShare, SessionId, TabId};
use serde_json::{Value, json};
use url::Url;

const PUBLIC_URL: &str = "http://93.184.216.34/";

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
    Reply::Result(json!({"result": {"value": ["http://93.184.216.34/", "Example"]}}))
}

fn snapshot_small(_: Value) -> Reply {
    Reply::Result(json!({"data": "MHTML"}))
}

fn snapshot_2_5_mib(_: Value) -> Reply {
    Reply::Result(json!({"data": "x".repeat(2_621_440)}))
}

/// A fake page: one target, the page state, and the given snapshot handler.
fn fake_with(snapshot: Handler) -> FakeCdp {
    let fake = FakeCdp::start();
    fake.script("Target.createTarget", target_created);
    fake.script("Target.attachToTarget", target_attached);
    fake.script("Target.closeTarget", empty);
    fake.script("Page.navigate", empty);
    fake.script("Runtime.enable", empty);
    fake.script("Log.enable", empty);
    fake.script("Runtime.evaluate", page_state);
    fake.script("Page.captureSnapshot", snapshot);
    fake
}

async fn service(fake: &FakeCdp) -> BrowserService {
    BrowserService::connect_to(
        &fake.url(),
        UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
        4,
    )
    .await
    .expect("connect")
}

fn owner() -> SessionId {
    SessionId::new("browser:owner")
}

fn console_error(text: &str) -> Value {
    json!({
        "method": "Runtime.consoleAPICalled",
        "params": {"type": "error", "args": [{"type": "string", "value": text}]},
        "sessionId": "cdp-1"
    })
}

fn console_info(text: &str) -> Value {
    json!({
        "method": "Runtime.consoleAPICalled",
        "params": {"type": "log", "args": [{"type": "string", "value": text}]},
        "sessionId": "cdp-1"
    })
}

fn log_error(text: &str) -> Value {
    json!({
        "method": "Log.entryAdded",
        "params": {"entry": {"level": "error", "text": text, "url": "http://93.184.216.34/app.js", "lineNumber": 3}},
        "sessionId": "cdp-1"
    })
}

/// Waits until the tab's buffer holds `want` errors, polling with a deadline, and returns the share of that moment.
async fn share_until(
    svc: &BrowserService,
    owner: &SessionId,
    tab: &TabId,
    max: usize,
    want: usize,
) -> PageShare {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let page = svc.share_page(owner, tab, max).await.expect("share");
        if page.errors.len() >= want || Instant::now() >= deadline {
            return page;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn open(svc: &BrowserService, owner: &SessionId) -> TabId {
    let url = Url::parse(PUBLIC_URL).expect("url");
    svc.open_tab(owner.clone(), &url).await.expect("open")
}

fn messages(page: &PageShare) -> Vec<&str> {
    page.errors.iter().map(|e| e.message.as_str()).collect()
}

#[tokio::test]
async fn three_errors_kept_and_info_dropped() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    // The info entry comes first, so it is buffered before the third error is seen.
    fake.emit(console_info("hello"));
    fake.emit(console_error("e1"));
    fake.emit(console_error("e2"));
    fake.emit(log_error("e3"));
    let page = share_until(&svc, &owner(), &tab, 10, 3).await;
    assert_eq!(messages(&page), vec!["e1", "e2", "e3"]);
    assert!(page.errors.iter().all(|e| e.level == "error"));
    assert_eq!(page.url, PUBLIC_URL);
    assert_eq!(page.title, "Example");
}

#[tokio::test]
async fn max_errors_keeps_the_two_most_recent() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    fake.emit(console_error("e1"));
    fake.emit(console_error("e2"));
    fake.emit(console_error("e3"));
    share_until(&svc, &owner(), &tab, 10, 3).await;
    let page = svc.share_page(&owner(), &tab, 2).await.expect("share");
    assert_eq!(messages(&page), vec!["e2", "e3"]);
}

#[tokio::test]
async fn thirty_errors_are_all_within_the_window() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    for i in 0..30 {
        fake.emit(console_error(&format!("e{i}")));
    }
    let page = share_until(&svc, &owner(), &tab, 200, 30).await;
    assert_eq!(page.errors.len(), 30);
    assert_eq!(page.errors.last().map(|e| e.message.as_str()), Some("e29"));
}

#[tokio::test]
async fn snapshot_over_the_limit_is_none() {
    let fake = fake_with(snapshot_2_5_mib);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    let page = svc.share_page(&owner(), &tab, 10).await.expect("share");
    assert!(page.snapshot_base64.is_none());
}

#[tokio::test]
async fn small_snapshot_is_base64_encoded() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    let page = svc.share_page(&owner(), &tab, 10).await.expect("share");
    assert_eq!(page.snapshot_base64.as_deref(), Some("TUhUTUw="));
}

#[tokio::test]
async fn error_text_stays_plain_text_and_renders_escaped() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    let raw = "<img src=x onerror=alert(1)>";
    fake.emit(console_error(raw));
    let page = share_until(&svc, &owner(), &tab, 10, 1).await;
    assert_eq!(page.errors[0].message, raw);
    let block = render_share(&page);
    assert!(block.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(!block.contains("<img"));
}

#[tokio::test]
async fn tab_of_another_session_is_unknown() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    let other = SessionId::new("browser:other");
    let err = svc.share_page(&other, &tab, 10).await.expect_err("refused");
    assert!(matches!(err, BrowserError::UnknownTab(_)));
}

#[tokio::test]
async fn pending_shares_are_peeked_then_cleared_once_sent() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    let agent = SessionId::new("agent-1");
    let page = svc.share_page(&owner(), &tab, 10).await.expect("share");
    let id = svc.add_share(&owner(), &agent, page).await.expect("add");
    let peeked = svc.peek_agent_shares(&agent).await;
    assert_eq!(peeked.len(), 1);
    assert_eq!(peeked[0].0, id);
    svc.clear_agent_shares(&agent, &[id]).await;
    assert_eq!(svc.peek_agent_shares(&agent).await.len(), 0);
}

#[tokio::test]
async fn pending_shares_are_capped_per_pair() {
    let fake = fake_with(snapshot_small);
    let svc = service(&fake).await;
    let tab = open(&svc, &owner()).await;
    let agent = SessionId::new("agent-1");
    let page = svc.share_page(&owner(), &tab, 10).await.expect("share");
    for _ in 0..MAX_PENDING_SHARES {
        svc.add_share(&owner(), &agent, page.clone()).await.expect("room");
    }
    assert!(svc.add_share(&owner(), &agent, page).await.is_err());
}

#[test]
fn console_error_type_is_plain_data() {
    let e = ConsoleError { level: "error".to_owned(), message: "boom".to_owned() };
    assert_eq!(e.level, "error");
    assert!(u64::try_from(SNAPSHOT_LIMIT).is_ok());
}
