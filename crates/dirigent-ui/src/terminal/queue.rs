//! The queue of bytes waiting to go to `TERM_INPUT`: strictly ordered, one request in flight at a time, bounded, and
//! it drops (and counts) new input instead of growing when the server is slow. Pure; the glue runs the requests.

use std::collections::VecDeque;

use super::input::MAX_PASTE_BYTES;

/// Largest number of bytes waiting (not counting the request in flight).
pub const MAX_PENDING_BYTES: usize = 256 * 1024;
/// Largest number of chunks waiting.
pub const MAX_PENDING_CHUNKS: usize = 512;

/// What happened to a pushed chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Push {
    /// The chunk is queued.
    Queued,
    /// The queue was full; the chunk was dropped and counted.
    Dropped,
}

/// Ordered input with one request in flight.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputQueue {
    pending: VecDeque<Vec<u8>>,
    pending_bytes: usize,
    in_flight: bool,
    dropped: usize,
}

impl InputQueue {
    /// Queues a chunk behind the ones already waiting. Empty chunks are ignored. A chunk that would break either bound
    /// is dropped, never an older one, so what the terminal receives is always a prefix of what was typed.
    pub fn push(&mut self, bytes: Vec<u8>) -> Push {
        if bytes.is_empty() {
            return Push::Queued;
        }
        if self.pending.len() >= MAX_PENDING_CHUNKS || self.pending_bytes + bytes.len() > MAX_PENDING_BYTES {
            self.dropped += 1;
            return Push::Dropped;
        }
        self.pending_bytes += bytes.len();
        self.pending.push_back(bytes);
        Push::Queued
    }

    /// The next request body, or `None` while a request is in flight or nothing waits. Waiting chunks are joined in
    /// order up to the 64 KiB a request may carry, so fast typing makes fewer requests.
    pub fn next(&mut self) -> Option<Vec<u8>> {
        if self.in_flight {
            return None;
        }
        let mut body = self.pending.pop_front()?;
        while let Some(front) = self.pending.front() {
            if body.len() + front.len() > MAX_PASTE_BYTES {
                break;
            }
            body.extend(self.pending.pop_front().unwrap_or_default());
        }
        self.pending_bytes = self.pending.iter().map(Vec::len).sum();
        self.in_flight = true;
        Some(body)
    }

    /// The request in flight succeeded.
    pub fn complete(&mut self) {
        self.in_flight = false;
    }

    /// The request in flight failed. Waiting input is discarded (later bytes must not overtake the lost ones); the
    /// number of discarded chunks is added to the dropped count.
    pub fn fail(&mut self) {
        self.in_flight = false;
        self.dropped += self.pending.len();
        self.pending.clear();
        self.pending_bytes = 0;
    }

    /// Takes the number of chunks dropped since the last call, for the notice.
    pub fn take_dropped(&mut self) -> usize {
        std::mem::take(&mut self.dropped)
    }

    /// Whether a request is in flight.
    #[must_use]
    pub fn in_flight(&self) -> bool {
        self.in_flight
    }
}

/// The notice shown after input was dropped.
#[must_use]
pub fn dropped_notice(count: usize) -> String {
    format!("Input was too fast for the terminal: {count} keystroke group(s) were dropped.")
}
