//! Token bucket of a forge client (D5): 5 requests per second with a burst of 10. One bucket belongs to one forge client;
//! its clones share the state through `Arc<Mutex<..>>`. The lock covers only the arithmetic, the wait happens outside it.

use std::sync::Arc;

use tokio::sync::Mutex;
use tokio::time::{Duration, Instant};

/// Default refill rate in requests per second (D5).
pub const DEFAULT_RATE_PER_SEC: f64 = 5.0;
/// Default burst size (D5).
pub const DEFAULT_BURST: u32 = 10;

#[derive(Debug)]
struct State {
    /// Available tokens. Negative when requests are already queued for a later slot.
    tokens: f64,
    /// When the tokens were last refilled.
    last: Instant,
}

/// Cloneable handle to one token bucket.
#[derive(Debug, Clone)]
pub struct Bucket {
    state: Arc<Mutex<State>>,
    rate: f64,
    burst: f64,
}

impl Bucket {
    /// A full bucket that refills `rate_per_sec` tokens per second, up to `burst` tokens.
    ///
    /// A rate that is not a positive finite number falls back to [`DEFAULT_RATE_PER_SEC`], so the wait can never
    /// overflow.
    #[must_use]
    pub fn new(rate_per_sec: f64, burst: u32) -> Self {
        let rate =
            if rate_per_sec.is_finite() && rate_per_sec > 0.0 { rate_per_sec } else { DEFAULT_RATE_PER_SEC };
        let burst = f64::from(burst);
        Self { state: Arc::new(Mutex::new(State { tokens: burst, last: Instant::now() })), rate, burst }
    }

    /// Takes one token, sleeping until a token is available when the bucket is empty.
    ///
    /// The token is reserved while the lock is held, so concurrent callers queue in order and never share a slot.
    pub async fn take(&self) {
        let wait = {
            let mut state = self.state.lock().await;
            let now = Instant::now();
            let refill = now.saturating_duration_since(state.last).as_secs_f64() * self.rate;
            state.tokens = (state.tokens + refill).min(self.burst);
            state.last = now;
            state.tokens -= 1.0;
            if state.tokens >= 0.0 { None } else { Some(Duration::from_secs_f64(-state.tokens / self.rate)) }
        };
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
        }
    }
}
