//! Resource limits of the terminal layer (design decision D13) and the pure helpers that enforce them.
//!
//! The constants are the defaults of [`crate::manager::ManagerConfig`]. The helpers hold no state, except
//! [`Throttle`], which is a token bucket driven by the caller's clock.

use std::time::{Duration, Instant};

use crate::error::TermError;

/// Terminals one session may hold.
pub const MAX_PER_SESSION: usize = 8;
/// Terminals the server may hold.
pub const MAX_TOTAL: usize = 64;
/// Largest input accepted by one write, in bytes.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// Bytes read from a PTY by one read.
pub const READ_BUF: usize = 16 * 1024;
/// Output rate above which a terminal's reads are paused, in bytes per second.
pub const OUTPUT_CAP_BYTES_PER_SEC: u64 = 16 * 1024 * 1024;
/// Frames kept per terminal for resume.
pub const RING_FRAMES: usize = 256;
/// Estimated serialised bytes of the frames kept per terminal for resume.
pub const RING_BYTES: usize = 1 << 20;
/// How long an exited terminal with no client is kept before it is reaped.
pub const IDLE_GRACE: Duration = Duration::from_mins(30);
/// How long a live terminal with no client is kept before it is closed.
pub const MAX_LIVE_NO_CLIENT: Duration = Duration::from_hours(24);
/// Open files per terminal child. A value only: P2 does not apply it (no unsafe `pre_exec`, see the design).
pub const RLIMIT_NOFILE: u64 = 1024;
/// Processes per user for a terminal child. A value only: P2 does not apply it.
pub const RLIMIT_NPROC: u64 = 512;

/// Checks the default create limits. See [`check_create_with`].
///
/// # Errors
/// [`TermError::Limit`] with `"per session"` or `"total"`.
pub fn check_create(per_session: usize, total: usize) -> Result<(), TermError> {
    check_create_with(per_session, total, MAX_PER_SESSION, MAX_TOTAL)
}

/// Checks whether one more terminal fits, given the count held by the session and by the server.
///
/// # Errors
/// [`TermError::Limit`] with `"per session"` when the session is full, `"total"` when the server is full.
pub fn check_create_with(
    per_session: usize,
    total: usize,
    max_per_session: usize,
    max_total: usize,
) -> Result<(), TermError> {
    if per_session >= max_per_session {
        return Err(TermError::Limit("per session"));
    }
    if total >= max_total {
        return Err(TermError::Limit("total"));
    }
    Ok(())
}

/// Checks the size of one write to a terminal.
///
/// # Errors
/// [`TermError::Limit`] with `"input"` when `len` is over [`MAX_INPUT_BYTES`].
pub fn check_input(len: usize) -> Result<(), TermError> {
    if len > MAX_INPUT_BYTES { Err(TermError::Limit("input")) } else { Ok(()) }
}

/// Token bucket over bytes of PTY output.
///
/// The bucket starts empty (no burst) and refills at `rate` bytes per second, holding at most one second of credit.
/// [`Throttle::take`] charges the bytes of a read and returns how long the reader must pause before the next read.
/// The pause is whole milliseconds, rounded up; a debt below one millisecond of credit is not paused for.
#[derive(Debug, Clone)]
pub struct Throttle {
    rate: u128,
    /// Credit in bytes; negative when the reader owes time.
    balance: i128,
    last: Instant,
}

impl Throttle {
    /// Creates a throttle at `rate_bytes_per_sec` (a rate of 0 is treated as 1), starting at `now`.
    #[must_use]
    pub fn new(rate_bytes_per_sec: u64, now: Instant) -> Self {
        Self { rate: u128::from(rate_bytes_per_sec.max(1)), balance: 0, last: now }
    }

    /// Charges `bytes` read at `now` and returns the pause needed before the next read (zero when none).
    pub fn take(&mut self, bytes: usize, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.last).as_nanos();
        self.last = now;
        let credit = i128::try_from(elapsed * self.rate / 1_000_000_000).unwrap_or(i128::MAX);
        let cap = i128::try_from(self.rate).unwrap_or(i128::MAX);
        self.balance = (self.balance.saturating_add(credit)).min(cap);
        self.balance = self.balance.saturating_sub(i128::try_from(bytes).unwrap_or(i128::MAX));
        if self.balance >= 0 {
            return Duration::ZERO;
        }
        let debt = self.balance.unsigned_abs();
        // A debt worth less than one millisecond of credit is not paused for.
        if debt * 1000 < self.rate {
            return Duration::ZERO;
        }
        // Round up, so the credit earned during the pause covers the whole debt.
        let millis = (debt * 1000).div_ceil(self.rate);
        Duration::from_millis(u64::try_from(millis).unwrap_or(u64::MAX))
    }
}
