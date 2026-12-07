//! Injected clock of the forge client, its buckets and the poll loop (PI12). Production uses [`SystemClock`], which is
//! tokio's clock. Tests use [`ManualClock`]: time moves only when a test calls [`ManualClock::advance`], so no test
//! waits on wall-clock time and no test pauses tokio's clock over real sockets.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::watch;
use tokio::time::Instant;

/// A boxed future that waits on a clock.
pub type Sleep<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Source of time for the buckets, the backoff and the poll loop.
pub trait Clock: Send + Sync + fmt::Debug {
    /// Monotonic time elapsed since the clock was created.
    fn now(&self) -> Duration;

    /// Waits for `duration` on this clock.
    fn sleep(&self, duration: Duration) -> Sleep<'_>;

    /// Seconds since the Unix epoch, used to read rate-limit reset headers.
    fn unix_secs(&self) -> u64;
}

/// The production clock: tokio's monotonic time and the system wall clock.
#[derive(Debug)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    /// A clock that starts now.
    #[must_use]
    pub fn new() -> Self {
        Self { start: Instant::now() }
    }

    /// A shared system clock.
    #[must_use]
    pub fn shared() -> Arc<dyn Clock> {
        Arc::new(Self::new())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        Instant::now().saturating_duration_since(self.start)
    }

    fn sleep(&self, duration: Duration) -> Sleep<'_> {
        Box::pin(tokio::time::sleep(duration))
    }

    fn unix_secs(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }
}

/// A clock that moves only when [`ManualClock::advance`] is called. Sleepers wake when the clock reaches their deadline.
#[derive(Debug)]
pub struct ManualClock {
    now: watch::Sender<Duration>,
    unix_base: u64,
}

impl ManualClock {
    /// A manual clock at zero, whose Unix time starts at `unix_base` seconds.
    #[must_use]
    pub fn new(unix_base: u64) -> Self {
        let (now, _) = watch::channel(Duration::ZERO);
        Self { now, unix_base }
    }

    /// Moves the clock forward by `duration` and wakes every sleeper whose deadline has passed.
    pub fn advance(&self, duration: Duration) {
        self.now.send_modify(|now| *now += duration);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Duration {
        *self.now.borrow()
    }

    fn sleep(&self, duration: Duration) -> Sleep<'_> {
        let deadline = self.now() + duration;
        let mut rx = self.now.subscribe();
        Box::pin(async move {
            while *rx.borrow_and_update() < deadline {
                if rx.changed().await.is_err() {
                    return;
                }
            }
        })
    }

    fn unix_secs(&self) -> u64 {
        self.unix_base + self.now().as_secs()
    }
}
