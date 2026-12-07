//! PI12 tests of the injected clock and the poll budget bucket. No sockets, no wall-clock sleeps: time moves only through
//! [`ManualClock::advance`].
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]

use std::sync::Arc;
use std::time::Duration;

use dirigent_forge::bucket::Bucket;
use dirigent_forge::client::{POLL_BUDGET_PER_HOUR, POLL_BURST, new_poll_bucket};
use dirigent_forge::clock::{Clock, ManualClock};

/// The clock sleeps until it is advanced: a sleeper does not wake before its deadline. The deadline is fixed when the
/// sleep is created, so the sleep future is created before time moves.
#[tokio::test]
async fn manual_clock_wakes_sleepers_only_at_their_deadline() {
    let clock = ManualClock::new(0);
    let mut sleep = clock.sleep(Duration::from_secs(10));
    clock.advance(Duration::from_secs(9));
    let early = tokio::time::timeout(Duration::ZERO, &mut sleep).await;
    assert!(early.is_err(), "a sleeper woke before its deadline");
    clock.advance(Duration::from_secs(1));
    sleep.await;
}

/// The poll budget starts with its burst. Two takes are immediate, and the third would wait for a refill.
#[tokio::test]
async fn poll_budget_starts_with_its_burst_only() {
    let clock = Arc::new(ManualClock::new(0));
    let bucket = new_poll_bucket(clock);
    assert_eq!(bucket.wait_hint().await, Duration::ZERO);
    bucket.take().await;
    bucket.take().await;
    assert!(bucket.wait_hint().await > Duration::ZERO, "the third poll must wait for a refill");
}

/// One refill token of the poll budget takes 3600 / (budget - burst) seconds. The hourly cap is the budget itself.
#[tokio::test]
async fn poll_budget_refill_gives_the_hourly_cap() {
    let clock = Arc::new(ManualClock::new(0));
    let bucket = new_poll_bucket(clock);
    bucket.take().await;
    bucket.take().await;
    let wait = bucket.wait_hint().await.as_secs_f64();
    let expected = 3600.0 / f64::from(POLL_BUDGET_PER_HOUR - POLL_BURST);
    assert!((wait - expected).abs() < 0.01, "one refill should take {expected} s, got {wait} s");
}

/// User calls and polls use different buckets: exhausting the poll budget leaves the user bucket untouched.
#[tokio::test]
async fn exhausted_poll_budget_does_not_delay_the_user_bucket() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(0));
    let user = Bucket::with_clock(5.0, 10, Arc::clone(&clock));
    let poll = new_poll_bucket(Arc::clone(&clock));
    poll.take().await;
    poll.take().await;
    assert!(poll.wait_hint().await > Duration::ZERO);
    assert_eq!(user.wait_hint().await, Duration::ZERO, "the user bucket must not share the poll budget");
}
