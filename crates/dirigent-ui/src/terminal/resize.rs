//! Debounce of `TERM_RESIZE`: a drag on a splitter reports many sizes, and only the one that stays for a quiet period is
//! sent. Pure: the glue passes the clock in as milliseconds.

use dirigent_types::TermSize;

/// Quiet period in milliseconds before a new size is sent.
pub const QUIET_MS: u64 = 150;

/// The pending size and the time it last changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResizeDebounce {
    pending: Option<(TermSize, u64)>,
}

impl ResizeDebounce {
    /// Records a measured size. The same size as the pending one keeps its timestamp, so a noisy observer that repeats
    /// a value does not keep postponing the send.
    pub fn observe(&mut self, size: TermSize, now_ms: u64) {
        match self.pending {
            Some((pending, _)) if pending == size => {}
            _ => self.pending = Some((size, now_ms)),
        }
    }

    /// The size to send now, if one waited for [`QUIET_MS`] and differs from the size the terminal has (`current`).
    /// Returning a size, or finding it equal to `current`, consumes it.
    pub fn poll(&mut self, now_ms: u64, current: TermSize) -> Option<TermSize> {
        let (size, since) = self.pending?;
        if now_ms.saturating_sub(since) < QUIET_MS {
            return None;
        }
        self.pending = None;
        (size != current).then_some(size)
    }
}
