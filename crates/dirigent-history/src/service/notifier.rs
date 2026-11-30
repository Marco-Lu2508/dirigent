//! Tells the change callback about new revisions, at most once per interval.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use super::Core;

/// The first change is announced at once; changes within the interval after a call are collected into one
/// call that fires when the interval is over.
pub(super) struct Notifier {
    announced: u64,
    last_call: Option<Instant>,
    due: Option<Instant>,
}

impl Notifier {
    pub(super) fn new(core: &Core) -> Self {
        Self { announced: core.catalog.revision().unwrap_or(0), last_call: None, due: None }
    }

    /// Looks at the revision after a step of work and announces it when it grew.
    pub(super) fn after_change(&mut self, core: &Core) {
        let revision = core.catalog.revision().unwrap_or(self.announced);
        if revision > self.announced && self.due.is_none() {
            let interval = core.config.notify_interval;
            self.due = Some(self.last_call.map_or_else(Instant::now, |last| last + interval));
        }
        self.fire_if_due(core);
    }

    /// Announces a collected change whose interval is over.
    pub(super) fn fire_if_due(&mut self, core: &Core) {
        if self.due.is_none_or(|due| Instant::now() < due) {
            return;
        }
        self.due = None;
        let revision = core.catalog.revision().unwrap_or(self.announced);
        if revision <= self.announced {
            return;
        }
        self.announced = revision;
        self.last_call = Some(Instant::now());
        if let Some(callback) = core.callback()
            && catch_unwind(AssertUnwindSafe(|| callback(revision))).is_err()
        {
            tracing::error!("the history change callback panicked");
        }
    }

    /// How long until a collected change has to be announced.
    pub(super) fn wait(&self) -> Option<Duration> {
        self.due.map(|due| due.saturating_duration_since(Instant::now()))
    }
}
