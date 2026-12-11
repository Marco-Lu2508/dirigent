//! Acceptance tests of the tabs, sessions and actions of the browser service (P4 PB5). Every test runs against the
//! fake CDP of PB2; no real Chromium and no real network are used. Public IP literals never trigger DNS.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dirigent_browser::BrowserError;
use dirigent_browser::BrowserService;
use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Reply};
use dirigent_types::{BrowserAction, SessionId, TabId};
use serde_json::{Value, json};
use url::Url;

const PUBLIC_URL: &str = "http://93.184.216.34/";

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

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

/// A fake with every method the tab code sends scripted, so each target id is unique per call.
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

async fn service(fake: &FakeCdp, max: u32) -> BrowserService {
    BrowserService::connect_to(
        &fake.url(),
        UrlPolicy::new(vec![HostRule::parse("93.184.216.34").expect("ip rule")]),
        max,
    )
    .await
    .unwrap()
}

fn count(fake: &FakeCdp, method: &str) -> usize {
    fake.received().iter().filter(|(m, _)| m == method).count()
}

/// Test 1: `open_tab` creates one target and attaches it with `flatten: true`.
#[tokio::test]
async fn open_tab_creates_and_attaches_flattened() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let session = SessionId::new("A");
    svc.open_tab(session, &url(PUBLIC_URL)).await.unwrap();
    assert_eq!(count(&fake, "Target.createTarget"), 1);
    let attach =
        fake.received().into_iter().find(|(m, _)| m == "Target.attachToTarget").expect("attach sent");
    assert_eq!(attach.1["flatten"], json!(true));
    assert_eq!(attach.1["targetId"], json!("target-1"));
}

/// Test 2: `max_tabs_per_session` + 1 opens: the last one returns `TabLimit`.
#[tokio::test]
async fn tab_limit_is_enforced_per_session() {
    let fake = fake();
    let svc = service(&fake, 2).await;
    let session = SessionId::new("A");
    svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    let err = svc.open_tab(session, &url(PUBLIC_URL)).await.unwrap_err();
    assert!(matches!(err, BrowserError::TabLimit), "got {err:?}");
    // Another session has its own allowance.
    svc.open_tab(SessionId::new("B"), &url(PUBLIC_URL)).await.unwrap();
}

/// Test 3: a private address is refused before any Page.navigate.
#[tokio::test]
async fn blocked_url_sends_no_navigate() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let err = svc.open_tab(SessionId::new("A"), &url("http://10.0.0.1/")).await.unwrap_err();
    assert!(matches!(err, BrowserError::BlockedUrl(_)), "got {err:?}");
    assert_eq!(count(&fake, "Page.navigate"), 0);
    assert_eq!(count(&fake, "Target.createTarget"), 0);
}

/// Test 4: a session cannot act on another session's tab.
#[tokio::test]
async fn act_on_other_sessions_tab_is_unknown() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let tab = svc.open_tab(SessionId::new("B"), &url(PUBLIC_URL)).await.unwrap();
    let err = svc.act(&SessionId::new("A"), &tab, BrowserAction::Wait { ms: 0 }).await.unwrap_err();
    assert!(matches!(err, BrowserError::UnknownTab(ref t) if *t == tab), "got {err:?}");
    let missing = svc.act(&SessionId::new("B"), &TabId::new("nope"), BrowserAction::Wait { ms: 0 }).await;
    assert!(matches!(missing, Err(BrowserError::UnknownTab(_))));
}

/// Test 5: Click sends a pressed and then a released mouse event at the given coordinates.
#[tokio::test]
async fn click_sends_pressed_then_released() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let session = SessionId::new("A");
    let tab = svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    let before = fake.received().len();
    svc.act(&session, &tab, BrowserAction::Click { x: 10.0, y: 20.0 }).await.unwrap();
    let mouse: Vec<Value> = fake.received()[before..]
        .iter()
        .filter(|(m, _)| m == "Input.dispatchMouseEvent")
        .map(|(_, p)| p.clone())
        .collect();
    assert_eq!(mouse.len(), 2);
    assert_eq!(mouse[0]["type"], json!("mousePressed"));
    assert_eq!(mouse[1]["type"], json!("mouseReleased"));
    for event in &mouse {
        assert_eq!(event["x"], json!(10.0));
        assert_eq!(event["y"], json!(20.0));
    }
}

/// Test 6: Type longer than 4,000 characters is rejected before any CDP call.
#[tokio::test]
async fn long_type_is_rejected_before_cdp() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let session = SessionId::new("A");
    let tab = svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    let before = fake.received().len();
    let text = "x".repeat(4_001);
    let err = svc.act(&session, &tab, BrowserAction::Type { text }).await.unwrap_err();
    assert!(matches!(err, BrowserError::Invalid(_)), "got {err:?}");
    assert_eq!(fake.received().len(), before);
}

/// Test 7: `close_session` closes each target once; a second call is a no-op.
#[tokio::test]
async fn close_session_closes_each_target_once() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let session = SessionId::new("A");
    svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    svc.close_session(&session).await;
    assert_eq!(count(&fake, "Target.closeTarget"), 2);
    svc.close_session(&session).await;
    assert_eq!(count(&fake, "Target.closeTarget"), 2);
}

/// Test 8: Navigate to a private address is refused again, and no Page.navigate is sent for it.
#[tokio::test]
async fn navigate_action_repeats_the_policy_check() {
    let fake = fake();
    let svc = service(&fake, 4).await;
    let session = SessionId::new("A");
    let tab = svc.open_tab(session.clone(), &url(PUBLIC_URL)).await.unwrap();
    let navigates = count(&fake, "Page.navigate");
    let action = BrowserAction::Navigate { url: "http://10.0.0.1/".to_owned() };
    let err = svc.act(&session, &tab, action).await.unwrap_err();
    assert!(matches!(err, BrowserError::BlockedUrl(_)), "got {err:?}");
    assert_eq!(count(&fake, "Page.navigate"), navigates);
}
