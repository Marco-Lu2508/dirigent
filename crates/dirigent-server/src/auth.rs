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

/// Per-client sliding-window limiter for pairing attempts.
#[derive(Debug, Default)]
pub struct PairLimiter {
    attempts: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
}

impl PairLimiter {
    /// Records an attempt from `addr` at `now`. Returns `false` if the client already made
    /// [`PAIR_MAX_ATTEMPTS`] attempts within [`PAIR_WINDOW`], in which case nothing is recorded.
    pub fn allow(&self, addr: IpAddr, now: Instant) -> bool {
        let Ok(mut map) = self.attempts.lock() else {
            // INVARIANT: the lock is only held for these few lines and never across a panic, so poisoning is
            // unreachable in practice; failing closed is the safe answer if it ever happens.
            return false;
        };
        let entries = map.entry(addr).or_default();
        while entries.front().is_some_and(|t| now.duration_since(*t) >= PAIR_WINDOW) {
            entries.pop_front();
        }
        if entries.len() >= PAIR_MAX_ATTEMPTS {
            return false;
        }
        entries.push_back(now);
        true
    }
}
