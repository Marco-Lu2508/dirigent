//! Token bucket of a forge client (D5): 5 requests per second with a burst of 10. One bucket belongs to one forge client;
//! its clones share the state through `Arc<Mutex<..>>`. The lock covers only the arithmetic, the wait happens outside it.
//! Time comes from an injected [`Clock`], so tests advance time by hand instead of waiting.

use std::sync::Arc;

use tokio::sync::Mutex;
use tokio::time::Duration;

use crate::clock::{Clock, SystemClock};

/// Default refill rate in requests per second (D5).
pub const DEFAULT_RATE_PER_SEC: f64 = 5.0;
/// Default burst size (D5).
pub const DEFAULT_BURST: u32 = 10;

#[derive(Debug)]
struct State {
    /// Available tokens. Negative when requests are already queued for a later slot.
    tokens: f64,
    /// Clock reading when the tokens were last refilled.
    last: Duration,
}

/// Cloneable handle to one token bucket.
#[derive(Debug, Clone)]
pub struct Bucket {
    state: Arc<Mutex<State>>,
    rate: f64,
    burst: f64,
    clock: Arc<dyn Clock>,
}

impl Bucket {
    /// A full bucket on the system clock that refills `rate_per_sec` tokens per second, up to `burst` tokens.
    ///
    /// A rate that is not a positive finite number falls back to [`DEFAULT_RATE_PER_SEC`], so the wait can never
    /// overflow.
    #[must_use]
    pub fn new(rate_per_sec: f64, burst: u32) -> Self {
        Self::with_clock(rate_per_sec, burst, SystemClock::shared())
    }

    /// Like [`Bucket::new`], with the clock the bucket reads and waits on. The bucket starts full.
    #[must_use]
    pub fn with_clock(rate_per_sec: f64, burst: u32, clock: Arc<dyn Clock>) -> Self {
        Self::build(rate_per_sec, burst, clock, f64::from(burst))
    }

    /// A bucket that starts empty, so its total number of takes can never exceed `rate * elapsed` time. The poll
    /// budget uses it: the first poll waits for a refill instead of spending a full burst at start.
    #[must_use]
    pub fn with_clock_empty(rate_per_sec: f64, burst: u32, clock: Arc<dyn Clock>) -> Self {
        Self::build(rate_per_sec, burst, clock, 0.0)
    }

    fn build(rate_per_sec: f64, burst: u32, clock: Arc<dyn Clock>, tokens: f64) -> Self {
        let rate =
            if rate_per_sec.is_finite() && rate_per_sec > 0.0 { rate_per_sec } else { DEFAULT_RATE_PER_SEC };
        let burst = f64::from(burst);
        let last = clock.now();
        Self { state: Arc::new(Mutex::new(State { tokens, last })), rate, burst, clock }
    }

    /// Takes one token, sleeping on the clock until a token is available when the bucket is empty.
    ///
    /// The token is reserved while the lock is held, so concurrent callers queue in order and never share a slot.
    pub async fn take(&self) {
        let wait = {
            let mut state = self.state.lock().await;
            let now = self.clock.now();
            let refill = now.saturating_sub(state.last).as_secs_f64() * self.rate;
            state.tokens = (state.tokens + refill).min(self.burst);
            state.last = now;
            state.tokens -= 1.0;
            if state.tokens >= 0.0 { None } else { Some(Duration::from_secs_f64(-state.tokens / self.rate)) }
        };
        if let Some(wait) = wait {
            self.clock.sleep(wait).await;
        }
    }

    /// How long a [`Bucket::take`] would wait right now, without taking a token. Zero when a token is available.
    pub async fn wait_hint(&self) -> Duration {
        let state = self.state.lock().await;
        let now = self.clock.now();
        let refill = now.saturating_sub(state.last).as_secs_f64() * self.rate;
        let tokens = (state.tokens + refill).min(self.burst);
        if tokens >= 1.0 { Duration::ZERO } else { Duration::from_secs_f64((1.0 - tokens) / self.rate) }
    }

    /// The clock of the bucket, shared with the client that owns it.
    #[must_use]
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }
}
