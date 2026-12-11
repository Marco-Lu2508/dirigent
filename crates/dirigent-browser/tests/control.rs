//! Acceptance tests of PB8: takeover and cursor state of the browser service, through the fake CDP of PB2. No Chromium
//! runs and no real network is used; the public IP literal never triggers DNS.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Reply};
use dirigent_browser::{BrowserError, BrowserService};
use dirigent_types::{BrowserAction, BrowserEvent, BrowserFrame, SessionId, TabId};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::TryRecvError;
use url::Url;

const PUBLIC_URL: &str = "http://93.184.216.34/";
const WAIT: Duration = Duration::from_secs(5);

fn target_created(_: Value) -> Reply {
    Reply::Result(json!({"targetId": "target-1"}))
}

fn target_attached(_: Value) -> Reply {
    Reply::Result(json!({"sessionId": "cdp-1"}))
}

fn empty(_: Value) -> Reply {
    Reply::Result(json!({}))
}

/// The viewport for the cursor check; page state for every other evaluation.
// `Handler` is `fn(Value) -> Reply`, so the request must be taken by value.
#[allow(clippy::needless_pass_by_value)]
fn evaluate(params: Value) -> Reply {
    let expression = params.get("expression").and_then(Value::as_str).unwrap_or_default();
    if expression.contains("innerWidth") {
        Reply::Result(json!({"result": {"value": [1280, 800]}}))
    } else {
        Reply::Result(json!({"result": {"value": ["http://93.184.216.34/", "Example"]}}))
    }
}

fn fake() -> FakeCdp {
    let fake = FakeCdp::start();
    fake.script("Target.createTarget", target_created);
    fake.script("Target.attachToTarget", target_attached);
    fake.script("Target.closeTarget", empty);
    fake.script("Page.navigate", empty);
    fake.script("Page.startScreencast", empty);
    fake.script("Page.screencastFrameAck", empty);
    fake.script("Input.dispatchMouseEvent", empty);
    fake.script("Runtime.evaluate", evaluate);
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

fn url() -> Url {
    Url::parse(PUBLIC_URL).unwrap()
}

async fn open(svc: &BrowserService) -> TabId {
    svc.open_tab(owner(), &url()).await.unwrap()
}

fn click(x: f64, y: f64) -> BrowserAction {
    BrowserAction::Click { x, y }
}

/// Requests the fake received that dispatch input events.
fn dispatches(fake: &FakeCdp) -> usize {
    fake.received().iter().filter(|(method, _)| method.starts_with("Input.dispatch")).count()
}

fn count(fake: &FakeCdp, method: &str) -> usize {
    fake.received().iter().filter(|(m, _)| m == method).count()
}

/// One screencast frame of the tab's session; `ack` is the frame's own ack id.
fn frame_event(ack: u64) -> Value {
    json!({
        "method": "Page.screencastFrame",
        "sessionId": "cdp-1",
        "params": {
            "data": "QUJD",
            "metadata": {"deviceWidth": 1280, "deviceHeight": 800},
            "sessionId": ack
        }
    })
}

async fn next_frame(rx: &mut broadcast::Receiver<BrowserFrame>) -> BrowserFrame {
    tokio::time::timeout(WAIT, rx.recv()).await.expect("frame in time").expect("frame received")
}

/// Every event queued on the receiver now, in order.
fn drain(rx: &mut broadcast::Receiver<BrowserEvent>) -> Vec<BrowserEvent> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(event) => out.push(event),
            Err(TryRecvError::Lagged(_)) => {}
            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
        }
    }
    out
}

/// Test 1: while taken over, the agent's `act` is refused and no input event is sent.
#[tokio::test]
async fn agent_act_is_refused_while_taken_over() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    svc.takeover(&owner(), true).await;
    let err = svc.act(&owner(), &tab, click(10.0, 10.0)).await.unwrap_err();
    assert!(matches!(err, BrowserError::TakenOver));
    assert_eq!(dispatches(&fake), 0);
}

/// Test 2: the owner's input is forwarded as one mouse press and release pair while taken over.
#[tokio::test]
async fn owner_input_is_forwarded_while_taken_over() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    svc.takeover(&owner(), true).await;
    svc.input(&owner(), &tab, click(10.0, 10.0)).await.unwrap();
    assert_eq!(count(&fake, "Input.dispatchMouseEvent"), 2);
}

/// Test 3: input while not taken over is refused (the stream answers it with `forbidden`).
#[tokio::test]
async fn input_without_takeover_is_refused() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    let err = svc.input(&owner(), &tab, click(10.0, 10.0)).await.unwrap_err();
    assert!(matches!(err, BrowserError::NotTakenOver));
    assert_eq!(dispatches(&fake), 0);
}

/// Test 4: after the takeover is released, the agent's next `act` succeeds.
#[tokio::test]
async fn agent_act_succeeds_after_release() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    svc.takeover(&owner(), true).await;
    svc.takeover(&owner(), false).await;
    svc.act(&owner(), &tab, click(10.0, 10.0)).await.unwrap();
    assert_eq!(count(&fake, "Input.dispatchMouseEvent"), 2);
}

/// Test 5: one `Takeover` event per transition; a repeated `true` emits nothing.
#[tokio::test]
async fn takeover_event_is_sent_once_per_transition() {
    let fake = fake();
    let svc = service(&fake).await;
    let mut events = svc.events();
    svc.takeover(&owner(), true).await;
    svc.takeover(&owner(), true).await;
    svc.takeover(&owner(), false).await;
    let expected = vec![
        BrowserEvent::Takeover { session: owner(), on: true },
        BrowserEvent::Takeover { session: owner(), on: false },
    ];
    assert_eq!(drain(&mut events), expected);
}

/// Test 6: the cursor of the next frame after a user input is the input point; after a takeover starts it is `None`.
#[tokio::test]
async fn cursor_follows_user_input_and_clears_on_takeover() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    svc.takeover(&owner(), true).await;
    let mut frames = svc.subscribe_frames(&owner(), &tab).await.unwrap();
    svc.input(&owner(), &tab, click(100.0, 200.0)).await.unwrap();
    fake.emit(frame_event(1));
    assert_eq!(next_frame(&mut frames).await.cursor, Some((100.0, 200.0)));
    svc.takeover(&owner(), false).await;
    svc.takeover(&owner(), true).await;
    fake.emit(frame_event(2));
    assert_eq!(next_frame(&mut frames).await.cursor, None);
}

/// Test 7 (cursor validation): a point outside the viewport or not finite is refused before anything is sent.
#[tokio::test]
async fn cursor_outside_viewport_or_not_finite_is_refused() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    svc.takeover(&owner(), true).await;
    let outside = svc.input(&owner(), &tab, click(5000.0, 10.0)).await.unwrap_err();
    assert!(matches!(outside, BrowserError::Invalid(_)));
    let not_finite = svc.input(&owner(), &tab, click(f64::NAN, 10.0)).await.unwrap_err();
    assert!(matches!(not_finite, BrowserError::Invalid(_)));
    assert_eq!(dispatches(&fake), 0);
}

/// Ending the session ends its takeover and emits the release.
#[tokio::test]
async fn ending_the_session_ends_the_takeover() {
    let fake = fake();
    let svc = service(&fake).await;
    let _tab = open(&svc).await;
    let mut events = svc.events();
    svc.takeover(&owner(), true).await;
    svc.close_session(&owner()).await;
    let expected = vec![
        BrowserEvent::Takeover { session: owner(), on: true },
        BrowserEvent::Takeover { session: owner(), on: false },
    ];
    assert_eq!(drain(&mut events), expected);
}

/// Closing one tab closes its target once; another session cannot close it and the tab is gone afterwards.
#[tokio::test]
async fn close_tab_closes_one_target_and_forgets_it() {
    let fake = fake();
    let svc = service(&fake).await;
    let tab = open(&svc).await;
    let other = SessionId::new("browser:other");
    let refused = svc.close_tab(&other, &tab).await.unwrap_err();
    assert!(matches!(refused, BrowserError::UnknownTab(_)));
    assert_eq!(count(&fake, "Target.closeTarget"), 0);
    svc.close_tab(&owner(), &tab).await.unwrap();
    assert_eq!(count(&fake, "Target.closeTarget"), 1);
    let gone = svc.act(&owner(), &tab, click(10.0, 10.0)).await.unwrap_err();
    assert!(matches!(gone, BrowserError::UnknownTab(_)));
}
