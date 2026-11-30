//! Access-token pairing and browser-session primitives.
//!
//! The operator's access token is stored only as an Argon2 hash under [`TOKEN_HASH_SETTING`]. Browser sessions are
//! identified by a random cookie value; the store keeps only its SHA-256 hex digest.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngExt;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Settings key under which the Argon2 hash of the access token is stored.
pub const TOKEN_HASH_SETTING: &str = "auth.token_hash";

/// Pairing attempts allowed per client address within [`PAIR_WINDOW`].
pub const PAIR_MAX_ATTEMPTS: usize = 5;

/// Sliding window for pairing attempts.
pub const PAIR_WINDOW: Duration = Duration::from_secs(60);

/// Errors of the authentication layer.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// Argon2 could not hash or parse a token.
    #[error("token hashing failed")]
    Hash,
}

/// Generates 32 random bytes encoded as unpadded base64url.
#[must_use]
pub fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rng().fill(&mut bytes[..]);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// SHA-256 of `value` as lowercase hex. This is what the store keeps for cookie values.
#[must_use]
pub fn sha256_hex(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest.iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Hashes the access token with Argon2id and a fresh salt, returning the PHC string.
///
/// # Errors
///
/// Returns [`AuthError::Hash`] if Argon2 fails.
pub fn hash_token(token: &str) -> Result<String, AuthError> {
    Argon2::default()
        .hash_password(token.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| AuthError::Hash)
}

/// Checks `token` against a PHC string produced by [`hash_token`]. A malformed hash never matches.
#[must_use]
pub fn verify_token(token: &str, phc: &str) -> bool {
    // An empty submitted token never matches, whatever the stored hash is. Checked before any hashing.
    if token.is_empty() {
        return false;
    }
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default().verify_password(token.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

/// Compares two strings in constant time. Different lengths compare unequal.
#[must_use]
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// Most distinct client addresses tracked at once. Beyond this, attempts from new addresses are refused.
pub const PAIR_MAX_ADDRESSES: usize = 10_000;

/// Per-client sliding-window limiter for pairing attempts. The map of addresses is bounded.
#[derive(Debug)]
pub struct PairLimiter {
    attempts: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
    max_addresses: usize,
}

impl Default for PairLimiter {
    fn default() -> Self {
        Self::with_capacity(PAIR_MAX_ADDRESSES)
    }
}

impl PairLimiter {
    /// A limiter that tracks at most `max_addresses` client addresses.
    #[must_use]
    pub fn with_capacity(max_addresses: usize) -> Self {
        Self { attempts: Mutex::new(HashMap::new()), max_addresses }
    }

    /// Records an attempt from `addr` at `now`. Returns `false` if the client already made
    /// [`PAIR_MAX_ATTEMPTS`] attempts within [`PAIR_WINDOW`], in which case nothing is recorded.
    ///
    /// A new address is refused when the map is full. Before refusing, addresses whose attempts have all expired
    /// are dropped, so the map only fills with live entries.
    pub fn allow(&self, addr: IpAddr, now: Instant) -> bool {
        let Ok(mut map) = self.attempts.lock() else {
            // INVARIANT: the lock is only held for these few lines and never across a panic, so poisoning is
            // unreachable in practice; failing closed is the safe answer if it ever happens.
            return false;
        };
        if !map.contains_key(&addr) && map.len() >= self.max_addresses {
            map.retain(|_, entries| {
                prune(entries, now);
                !entries.is_empty()
            });
            if map.len() >= self.max_addresses {
                return false;
            }
        }
        let entries = map.entry(addr).or_default();
        prune(entries, now);
        if entries.len() >= PAIR_MAX_ATTEMPTS {
            return false;
        }
        entries.push_back(now);
        true
    }

    /// Number of addresses currently tracked.
    #[cfg(test)]
    fn tracked(&self) -> usize {
        self.attempts.lock().map_or(0, |map| map.len())
    }
}

/// Drops attempts that have left the sliding window.
fn prune(entries: &mut VecDeque<Instant>, now: Instant) {
    while entries.front().is_some_and(|t| now.duration_since(*t) >= PAIR_WINDOW) {
        entries.pop_front();
    }
}

#[cfg(test)]
mod limiter_tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, last))
    }

    #[test]
    fn full_map_refuses_new_addresses_but_not_known_ones() {
        let limiter = PairLimiter::with_capacity(2);
        let now = Instant::now();
        assert!(limiter.allow(ip(1), now));
        assert!(limiter.allow(ip(2), now));
        assert!(!limiter.allow(ip(3), now), "a third address must be refused while the map is full");
        assert!(limiter.allow(ip(1), now), "an address already tracked keeps its own budget");
        assert_eq!(limiter.tracked(), 2);
    }

    #[test]
    fn expired_addresses_are_dropped_before_refusing() {
        let limiter = PairLimiter::with_capacity(2);
        let now = Instant::now();
        assert!(limiter.allow(ip(1), now));
        assert!(limiter.allow(ip(2), now));
        let later = now + PAIR_WINDOW;
        assert!(limiter.allow(ip(3), later), "expired addresses free their slots");
        assert_eq!(limiter.tracked(), 1, "the two expired addresses were removed");
    }

    #[test]
    fn per_address_budget_still_applies() {
        let limiter = PairLimiter::default();
        let now = Instant::now();
        for _ in 0..PAIR_MAX_ATTEMPTS {
            assert!(limiter.allow(ip(9), now));
        }
        assert!(!limiter.allow(ip(9), now));
    }
}
