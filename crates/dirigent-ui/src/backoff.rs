//! Reconnect delays for the event WebSocket.

use std::time::Duration;

/// First reconnect delay in milliseconds.
const FIRST_MS: u64 = 500;
/// Largest reconnect delay in milliseconds.
const MAX_MS: u64 = 10_000;

/// Exponential backoff: 0.5 s, doubling, capped at 10 s. Call [`Backoff::reset`] after a successful connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backoff {
    next_ms: u64,
}

impl Backoff {
    /// A backoff that starts at 0.5 s.
    #[must_use]
    pub const fn new() -> Self {
        Self { next_ms: FIRST_MS }
    }

    /// Returns the delay to wait before the next attempt and advances the schedule.
    pub fn next_delay(&mut self) -> Duration {
        let delay = Duration::from_millis(self.next_ms);
        self.next_ms = (self.next_ms * 2).min(MAX_MS);
        delay
    }

    /// Restarts the schedule at 0.5 s.
    pub fn reset(&mut self) {
        self.next_ms = FIRST_MS;
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_double_and_cap_at_ten_seconds() {
        let mut backoff = Backoff::new();
        let delays: Vec<f64> = (0..7).map(|_| backoff.next_delay().as_secs_f64()).collect();
        assert_eq!(delays, vec![0.5, 1.0, 2.0, 4.0, 8.0, 10.0, 10.0]);
    }

    #[test]
    fn reset_restarts_the_schedule() {
        let mut backoff = Backoff::new();
        backoff.next_delay();
        backoff.next_delay();
        backoff.reset();
        assert_eq!(backoff.next_delay(), Duration::from_millis(500));
    }
}
