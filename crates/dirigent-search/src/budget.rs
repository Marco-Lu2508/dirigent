//! Batching and result budget of a content search. Matches go to the sink in batches of [`BATCH_SIZE`]; the search
//! stops once `max_results` matches were produced, or once it is cancelled. A stopped search sends no further batch.

use dirigent_types::{ContentMatch, SearchEvent};

use crate::cancel::CancelToken;

/// Matches per `Batch` event.
pub const BATCH_SIZE: usize = 100;

/// Files scanned between two `Progress` events.
pub const PROGRESS_EVERY: u64 = 500;

/// Collects matches, sends them in batches and counts them against the budget.
pub struct Batcher<'a> {
    sink: &'a dyn Fn(SearchEvent),
    cancel: &'a CancelToken,
    pending: Vec<ContentMatch>,
    found: u64,
    max_results: u64,
    stopped: bool,
}

impl<'a> Batcher<'a> {
    /// A batcher that sends to `sink` and stops after `max_results` matches or when `cancel` is set.
    #[must_use]
    pub fn new(sink: &'a dyn Fn(SearchEvent), cancel: &'a CancelToken, max_results: u32) -> Self {
        Self {
            sink,
            cancel,
            pending: Vec::with_capacity(BATCH_SIZE),
            found: 0,
            max_results: u64::from(max_results),
            stopped: false,
        }
    }

    /// Adds one match. Returns `false` when the search must stop (budget reached or cancelled); the caller then stops
    /// walking and calls [`Batcher::finish`].
    pub fn push(&mut self, m: ContentMatch) -> bool {
        if self.stopped || self.found >= self.max_results {
            self.stopped = true;
            return false;
        }
        self.found += 1;
        self.pending.push(m);
        if self.pending.len() >= BATCH_SIZE || self.found >= self.max_results {
            self.flush();
        }
        if self.found >= self.max_results {
            self.stopped = true;
        }
        !self.stopped
    }

    /// Stops the search without sending the pending matches. Used when the walk notices a cancellation.
    pub fn halt(&mut self) {
        self.stopped = true;
        self.pending.clear();
    }

    /// Sends the last pending matches and returns `truncated`: `true` when the budget or a cancellation stopped the
    /// search before every file was scanned.
    #[must_use]
    pub fn finish(mut self) -> bool {
        if !self.stopped {
            self.flush();
        }
        self.stopped
    }

    /// Sends the pending matches as one batch. A cancellation seen here stops the search and drops the batch, so no
    /// batch follows the one during which the cancel was requested.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let matches = std::mem::take(&mut self.pending);
        if self.cancel.is_cancelled() {
            self.stopped = true;
            return;
        }
        (self.sink)(SearchEvent::Batch { matches });
    }
}
