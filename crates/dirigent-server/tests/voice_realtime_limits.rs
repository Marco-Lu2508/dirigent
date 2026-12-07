//! PFM5: the idle and maximum limits of the relay, with the clock injected (no wall-clock wait).
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

mod support;

use std::time::Duration;

use serde_json::json;
use support::realtime::{Rt, poll, send, try_next, until};
use support::sim_clock::secs;

/// Real time given to a frame that must NOT arrive.
const QUIET: Duration = Duration::from_millis(300);

// 6: the session closes at 600 s of silence and not at 599 s.
#[tokio::test]
async fn idle_session_closes_at_600_and_not_at_599() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    rt.sim.advance_to(secs(599));
    assert!(try_next(&mut ws, QUIET).await.is_none(), "closed before 600 s");
    assert_eq!(rt.server.app.realtime.active_count(), 1);
    rt.sim.advance_to(secs(600));
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "idle_timeout");
    poll("the provider to be closed", || rt.fake.closed()).await;
    poll("the slot to be free", || rt.server.app.realtime.active_count() == 0).await;
}

// Activity moves the idle deadline.
#[tokio::test]
async fn audio_from_the_browser_keeps_the_session_alive() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    rt.sim.advance_to(secs(300));
    send(&mut ws, &json!({ "type": "audio", "pcm16_b64": "AAE=" })).await;
    poll("the audio at the provider", || rt.fake.audio_received().len() == 1).await;
    rt.sim.advance_to(secs(899));
    assert!(try_next(&mut ws, QUIET).await.is_none(), "closed before 300 + 600 s");
    rt.sim.advance_to(secs(900));
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "idle_timeout");
}

// The idle limit also covers a socket that never sends `start`.
#[tokio::test]
async fn a_socket_that_never_starts_times_out() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.connect_with(&[]).await.expect("connect");
    rt.sim.advance_to(secs(599));
    assert!(try_next(&mut ws, QUIET).await.is_none());
    rt.sim.advance_to(secs(600));
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "idle_timeout");
    assert_eq!(rt.fake.connects(), 0);
}

// The hard maximum comes from the settings and wins over activity.
#[tokio::test]
async fn the_hard_maximum_ends_a_busy_session() {
    let rt = Rt::start_with(true, true, json!({ "idle_timeout_secs": 3600, "max_session_secs": 30 })).await;
    let mut ws = rt.open_ready().await;
    rt.sim.advance_to(secs(29));
    send(&mut ws, &json!({ "type": "audio", "pcm16_b64": "AAE=" })).await;
    poll("the audio at the provider", || rt.fake.audio_received().len() == 1).await;
    assert!(try_next(&mut ws, QUIET).await.is_none(), "closed before 30 s");
    rt.sim.advance_to(secs(30));
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "max_duration");
}
