//! Rate limiter of the shared view (CX10, decision D5): a token bucket per client address and one per link token, each
//! holding [`SHARE_REQUESTS_PER_MINUTE`] requests that refill over one minute. The shared view is the only route that
//! works without pairing, so this limiter is what bounds guessing of link tokens. The clock is passed in, so tests
//! need no sleeps.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Requests a client address, and a link token, may make to the shared view per minute.
pub const SHARE_REQUESTS_PER_MINUTE: u32 = 30;

/// Most distinct client addresses, and most distinct link tokens, tracked at once.
pub const SHARE_MAX_KEYS: usize = 10_000;

/// Length of the window over which an empty bucket refills.
const WINDOW: Duration = Duration::from_secs(60);

/// One token bucket. A bucket that has refilled to capacity is indistinguishable from an absent one.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    last: Instant,
}

impl Bucket {
    /// A bucket that starts full at `now`.
    fn full(now: Instant, capacity: f64) -> Self {
        Self { tokens: capacity, last: now }
    }

    /// Adds the tokens earned since the last refill, never above `capacity`.
    fn refill(&mut self, now: Instant, capacity: f64) {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + elapsed * capacity / WINDOW.as_secs_f64()).min(capacity);
        self.last = now;
    }
}

/// The buckets of one kind of key, bounded by `max_keys`.
#[derive(Debug)]
struct Table<K> {
    buckets: HashMap<K, Bucket>,
    max_keys: usize,
}

impl<K: Hash + Eq + Copy> Table<K> {
    /// Takes one token for `key`. Returns `false` when its bucket is empty, or when the table is full of keys that
    /// are still in use. Before refusing a new key, buckets that have refilled to capacity are dropped.
    fn take(&mut self, key: K, now: Instant, capacity: f64) -> bool {
        if !self.buckets.contains_key(&key) && self.buckets.len() >= self.max_keys {
            self.buckets.retain(|_, bucket| {
                bucket.refill(now, capacity);
                bucket.tokens < capacity
            });
            if self.buckets.len() >= self.max_keys {
                return false;
            }
        }
        let bucket = self.buckets.entry(key).or_insert_with(|| Bucket::full(now, capacity));
        bucket.refill(now, capacity);
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Takes one more token from `key` when its bucket exists. Never creates a bucket.
    fn penalize(&mut self, key: K, now: Instant, capacity: f64) {
        if let Some(bucket) = self.buckets.get_mut(&key) {
            bucket.refill(now, capacity);
            bucket.tokens = (bucket.tokens - 1.0).max(0.0);
        }
    }
}

/// The tables of one limiter, behind one lock.
#[derive(Debug)]
struct Tables {
    by_addr: Table<IpAddr>,
    by_token: Table<[u8; 32]>,
}

/// Per-address and per-token limiter of the shared view. Both tables are bounded, so memory stays bounded under
/// address or token flooding.
#[derive(Debug)]
pub struct ShareLimiter {
    state: Mutex<Tables>,
    capacity: f64,
}

impl Default for ShareLimiter {
    fn default() -> Self {
        Self::with_capacity(SHARE_MAX_KEYS)
    }
}

impl ShareLimiter {
    /// A limiter that tracks at most `max_keys` client addresses and at most `max_keys` link tokens.
    #[must_use]
    pub fn with_capacity(max_keys: usize) -> Self {
        Self {
            state: Mutex::new(Tables {
                by_addr: Table { buckets: HashMap::new(), max_keys },
                by_token: Table { buckets: HashMap::new(), max_keys },
            }),
            capacity: f64::from(SHARE_REQUESTS_PER_MINUTE),
        }
    }

    /// Admits one request from `addr` for the link whose token digest is `token`. The address bucket is charged
    /// first; the link bucket is only charged when the address is admitted. Fails closed if the lock is poisoned.
    pub fn admit(&self, addr: IpAddr, token: [u8; 32], now: Instant) -> bool {
        let Ok(mut tables) = self.state.lock() else {
            return false;
        };
        tables.by_addr.take(addr, now, self.capacity) && tables.by_token.take(token, now, self.capacity)
    }

    /// Charges a failed lookup one more token from the address and the link, so that a failure costs two tokens in
    /// total (the admitted request costs one).
    pub fn charge_failure(&self, addr: IpAddr, token: [u8; 32], now: Instant) {
        if let Ok(mut tables) = self.state.lock() {
            tables.by_addr.penalize(addr, now, self.capacity);
            tables.by_token.penalize(token, now, self.capacity);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::net::Ipv4Addr;

    use super::*;

    fn addr(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, last))
    }

    #[test]
    fn thirty_requests_pass_and_the_thirty_first_waits_for_refill() {
        let limiter = ShareLimiter::default();
        let start = Instant::now();
        let token = [1_u8; 32];
        for _ in 0..SHARE_REQUESTS_PER_MINUTE {
            assert!(limiter.admit(addr(1), token, start));
        }
        assert!(!limiter.admit(addr(1), token, start), "31st request in the same minute is refused");
        // Thirty tokens refill over sixty seconds, so one token is back after two.
        assert!(limiter.admit(addr(1), token, start + Duration::from_secs(2)));
    }

    #[test]
    fn a_failed_lookup_costs_two_tokens() {
        let limiter = ShareLimiter::default();
        let now = Instant::now();
        for n in 0..15_u8 {
            // A distinct link per attempt, so only the address bucket is shared.
            let token = [n; 32];
            assert!(limiter.admit(addr(2), token, now));
            limiter.charge_failure(addr(2), token, now);
        }
        assert!(!limiter.admit(addr(2), [99; 32], now), "fifteen failures used all thirty tokens");
    }

    #[test]
    fn the_link_bucket_limits_all_addresses_together() {
        let limiter = ShareLimiter::default();
        let now = Instant::now();
        let token = [7_u8; 32];
        for n in 0..SHARE_REQUESTS_PER_MINUTE {
            let last = u8::try_from(n + 1).unwrap();
            assert!(limiter.admit(addr(last), token, now));
        }
        assert!(
            !limiter.admit(addr(200), token, now),
            "thirty-first request for this link from a new address"
        );
    }

    #[test]
    fn bounded_table_refuses_new_keys_until_idle_buckets_refill() {
        let limiter = ShareLimiter::with_capacity(2);
        let now = Instant::now();
        assert!(limiter.admit(addr(1), [1; 32], now));
        assert!(limiter.admit(addr(2), [2; 32], now));
        assert!(!limiter.admit(addr(3), [3; 32], now), "table full of busy keys");
        // After a minute both buckets are full again: they are dropped and the new key fits.
        assert!(limiter.admit(addr(3), [3; 32], now + Duration::from_secs(60)));
    }
}
