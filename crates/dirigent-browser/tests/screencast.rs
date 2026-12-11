//! Acceptance tests 1 to 3 of PB7 (plus session end and cursor): the screencast of a tab through the fake CDP of PB2.
//! No Chromium runs and no real network is used; the public IP literal never triggers DNS.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use dirigent_browser::BrowserService;
use dirigent_browser::ssrf::{HostRule, UrlPolicy};
use dirigent_browser::testkit::{FakeCdp, Reply};
use dirigent_types::{BrowserAction, BrowserFrame, SessionId, TabId};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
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

fn page_state(_: Value) -> Reply {
    Reply::Result(json!({"result": {"value": ["http://93.184.216.34/", "Example"]}}))
}

/// A fake with every method the tab and screencast code sends scripted.
fn fake() -> FakeCdp {
    let fake = FakeCdp::start();
    fake.script("Target.createTarget", target_created);
    fake.script("Target.attachToTarget", target_attached);
    fake.script("Target.closeTarget", empty);
    fake.script("Page.navigate", empty);
    fake.script("Page.startScreencast", empty);
    fake.script("Page.screencastFrameAck", empty);
    fake.script("Input.dispatchMouseEvent", empty);
    fake.script("Runtime.evaluate", page_state);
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

/// One `Page.screencastFrame` event of the tab's session. `n` is the frame's ack id.
fn frame_event(n: u64) -> Value {
    json!({
        "method": "Page.screencastFrame",
        "sessionId": "cdp-1",
        "params": {
            "data": "QUJD",
            "metadata": {"deviceWidth": 800, "deviceHeight": 600},
            "sessionId": n,
        },
    })
}

async fn open(service: &BrowserService, session: &SessionId) -> TabId {
    let url = Url::parse(PUBLIC_URL).unwrap();
    service.open_tab(session.clone(), &url).await.expect("open tab")
}

async fn next_frame(rx: &mut broadcast::Receiver<BrowserFrame>) -> BrowserFrame {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .expect("frame within the wait")
        .expect("frame, not a closed stream")
}

fn acks(fake: &FakeCdp) -> usize {
    fake.received().iter().filter(|(method, _)| method == "Page.screencastFrameAck").count()
}

/// Polls `ready` every 10 ms until it holds; panics with `what` after 10 s.
async fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Test 1: three frames arrive as seq 1, 2, 3 and each one is acked.
#[tokio::test]
async fn three_frames_arrive_in_order_and_are_acked() {
    let fake = fake();
    let service = service(&fake).await;
    let session = SessionId::new("owner");
    let tab = open(&service, &session).await;
    let mut rx = service.subscribe_frames(&session, &tab).await.expect("subscribe");
    for n in 1..=3 {
        fake.emit(frame_event(n));
    }
    let mut seqs = Vec::new();
    for _ in 0..3 {
        seqs.push(next_frame(&mut rx).await.seq);
    }
    assert_eq!(seqs, vec![1, 2, 3]);
    wait_for("3 acks", || acks(&fake) == 3).await;
}

/// Test 2: a burst of 20 frames with no consumer reading; every frame is acked, and the subscriber gets fewer than 20.
#[tokio::test]
async fn burst_without_consumer_keeps_few_frames() {
    let fake = fake();
    let service = service(&fake).await;
    let session = SessionId::new("owner");
    let tab = open(&service, &session).await;
    let mut rx = service.subscribe_frames(&session, &tab).await.expect("subscribe");
    for n in 1..=20 {
        fake.emit(frame_event(n));
    }
    wait_for("20 acks", || acks(&fake) == 20).await;
    let mut delivered = 0;
    loop {
        match rx.try_recv() {
            Ok(_) => delivered += 1,
            Err(TryRecvError::Lagged(_)) => {}
            Err(_) => break,
        }
    }
    assert!(delivered > 0 && delivered < 20, "delivered {delivered} of 20");
}

/// Test 3: `frame_fps` 10 sets `everyNthFrame` to 6 in `Page.startScreencast`, with JPEG at quality 60.
#[tokio::test]
async fn frame_rate_sets_every_nth_frame() {
    let fake = fake();
    let service = service(&fake).await;
    let session = SessionId::new("owner");
    let tab = open(&service, &session).await;
    let _rx = service.subscribe_frames(&session, &tab).await.expect("subscribe");
    let start = fake
        .received()
        .into_iter()
        .find(|(method, _)| method == "Page.startScreencast")
        .map(|(_, params)| params)
        .expect("startScreencast sent");
    assert_eq!(start["everyNthFrame"], 6);
    assert_eq!(start["format"], "jpeg");
    assert_eq!(start["quality"], 60);
}

/// Ending the session closes every frame subscription of its tabs.
#[tokio::test]
async fn closing_the_session_ends_the_frames() {
    let fake = fake();
    let service = service(&fake).await;
    let session = SessionId::new("owner");
    let tab = open(&service, &session).await;
    let mut rx = service.subscribe_frames(&session, &tab).await.expect("subscribe");
    service.close_session(&session).await;
    let end = tokio::time::timeout(WAIT, rx.recv()).await.expect("closed within the wait");
    assert_eq!(end, Err(RecvError::Closed));
}

/// A subscriber from another session gets `UnknownTab`, never the frames of the owner's tab.
#[tokio::test]
async fn other_session_cannot_subscribe() {
    let fake = fake();
    let service = service(&fake).await;
    let owner = SessionId::new("owner");
    let tab = open(&service, &owner).await;
    let other = SessionId::new("other");
    let outcome = service.subscribe_frames(&other, &tab).await;
    assert!(matches!(outcome, Err(dirigent_browser::BrowserError::UnknownTab(_))));
}

/// The frame after a click carries the click's coordinates as its cursor.
#[tokio::test]
async fn frame_after_click_carries_the_cursor() {
    let fake = fake();
    let service = service(&fake).await;
    let session = SessionId::new("owner");
    let tab = open(&service, &session).await;
    let mut rx = service.subscribe_frames(&session, &tab).await.expect("subscribe");
    service.act(&session, &tab, BrowserAction::Click { x: 10.0, y: 20.0 }).await.expect("click");
    fake.emit(frame_event(1));
    assert_eq!(next_frame(&mut rx).await.cursor, Some((10.0, 20.0)));
}
