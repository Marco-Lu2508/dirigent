//! Catalog events on the global event path: job events coalesced to four per second per job, and a `Reload` hint for
//! a receiver that fell behind.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_types::{CatalogEvent, GlobalEvent, JobState, JobView};
use tokio::sync::broadcast;

use crate::hub::EventHub;

/// The shortest time between two non-final events of one job: four per second.
pub const MIN_JOB_GAP: Duration = Duration::from_millis(250);

/// A source of time, so tests can move it by hand.
pub trait Clock: Send + Sync {
    /// Time since an arbitrary fixed start; never goes backwards.
    fn elapsed(&self) -> Duration;
}

/// The real clock.
#[derive(Debug)]
pub struct SystemClock(Instant);

impl SystemClock {
    /// A clock that starts now.
    #[must_use]
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
}

/// Decides which job views are sent: at most one per [`MIN_JOB_GAP`] per job, and always the final one.
#[derive(Debug, Default)]
pub struct JobCoalescer {
    last_sent: HashMap<String, Duration>,
}

impl JobCoalescer {
    /// An empty coalescer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `view`, seen at `now`, is sent. A job's first event and every finished state pass.
    pub fn admit(&mut self, view: &JobView, now: Duration) -> bool {
        if matches!(view.state, JobState::Succeeded | JobState::Failed | JobState::Cancelled) {
            self.last_sent.remove(&view.job_id);
            return true;
        }
        let due =
            self.last_sent.get(&view.job_id).is_none_or(|last| now.saturating_sub(*last) >= MIN_JOB_GAP);
        if due {
            self.last_sent.insert(view.job_id.clone(), now);
        }
        due
    }

    /// Forgets every job (after a lag: the next event of each is sent).
    pub fn reset(&mut self) {
        self.last_sent.clear();
    }
}

/// Publishes a catalog event on the global path (one sequence and ring with the session events).
pub fn publish(hub: &EventHub, event: CatalogEvent) {
    hub.publish_global(GlobalEvent::Catalog(event));
}

/// Forwards job views to the hub until the channel closes. Views are coalesced; a receiver that lagged makes the
/// hub send `Reload`, so clients refetch the catalog and the jobs.
pub async fn forward_jobs(mut rx: broadcast::Receiver<JobView>, hub: Arc<EventHub>, clock: Arc<dyn Clock>) {
    let mut coalescer = JobCoalescer::new();
    loop {
        match rx.recv().await {
            Ok(view) => {
                if coalescer.admit(&view, clock.elapsed()) {
                    publish(&hub, CatalogEvent::Job(view));
                }
            }
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::debug!(missed, "catalog job receiver lagged; telling clients to reload");
                coalescer.reset();
                publish(&hub, CatalogEvent::Reload);
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}
