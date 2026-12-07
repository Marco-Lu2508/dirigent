//! Deterministic clock of the poll tests. Time moves only when [`run_to`] jumps it to the next pending deadline, and
//! each jump waits until the woken poll task has registered its next sleep, so the tick it ran has finished. No
//! wall-clock time is read and tokio's clock is never paused.
#![allow(dead_code)]
#![allow(clippy::expect_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use dirigent_forge::clock::{Clock, ManualClock, Sleep};

/// State shared by the clock and every sleep it hands out.
#[derive(Debug, Default)]
struct Shared {
    /// Sleeps registered and not yet finished or dropped, with their deadlines.
    pending: Mutex<Vec<(u64, Duration)>>,
    /// Number of sleeps ever registered: a task that registers a sleep has reached its next wait.
    registered: AtomicU64,
    next_id: AtomicU64,
    /// Held while time moves and while a sleep takes its deadline, so a deadline is never computed against stale time.
    gate: Mutex<()>,
}

/// A [`ManualClock`] that records its sleeps, so the driver knows the next deadline and when a task has gone back to
/// waiting.
#[derive(Debug)]
pub struct SimClock {
    manual: ManualClock,
    shared: Arc<Shared>,
}

impl SimClock {
    /// A shared clock at zero. Its Unix time starts at 1.8e9 seconds.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self { manual: ManualClock::new(1_800_000_000), shared: Arc::new(Shared::default()) })
    }

    /// Number of sleeps registered so far.
    #[must_use]
    pub fn registered(&self) -> u64 {
        self.shared.registered.load(Ordering::SeqCst)
    }

    /// The earliest deadline among the pending sleeps.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Duration> {
        self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, d)| *d).min()
    }

    /// Number of pending sleeps. Zero when no poll task waits on this clock.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Moves time forward to `target`. Never moves backwards.
    pub fn advance_to(&self, target: Duration) {
        let _gate = self.shared.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let step = target.saturating_sub(self.manual.now());
        if !step.is_zero() {
            self.manual.advance(step);
        }
    }
}

impl Clock for SimClock {
    fn now(&self) -> Duration {
        self.manual.now()
    }

    fn sleep(&self, duration: Duration) -> Sleep<'_> {
        let _gate = self.shared.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let deadline = self.manual.now() + duration;
        self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).push((id, deadline));
        self.shared.registered.fetch_add(1, Ordering::SeqCst);
        Box::pin(Guard { inner: self.manual.sleep(duration), id, shared: Arc::clone(&self.shared) })
    }

    fn unix_secs(&self) -> u64 {
        self.manual.unix_secs()
    }
}

/// One registered sleep. Dropping it, when the poll task stops waiting (finished or cancelled), removes it from the
/// pending list.
struct Guard<'a> {
    inner: Sleep<'a>,
    id: u64,
    shared: Arc<Shared>,
}

impl Future for Guard<'_> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.inner.as_mut().poll(cx)
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        let id = self.id;
        self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).retain(|(p, _)| *p != id);
    }
}

/// Yields to the runtime until `cond` holds. A real-time bound of 10 seconds only stops a hung test; no test time
/// is measured here. Yielding lets the poll task run and its socket I/O progress.
pub async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::task::yield_now().await;
    }
}

/// Runs the simulation up to `target`. Each pending deadline up to `target` fires in order, and after each one the
/// driver waits until the woken task has registered its next sleep. Then time is moved to `target`.
pub async fn run_to(sim: &SimClock, target: Duration) {
    while let Some(next) = sim.next_deadline() {
        if next > target {
            break;
        }
        let before = sim.registered();
        sim.advance_to(next);
        wait_until("the poll task to wait again", || sim.registered() > before).await;
    }
    sim.advance_to(target);
}

/// Whole seconds as a [`Duration`].
#[must_use]
pub fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}
