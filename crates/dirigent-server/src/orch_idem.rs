//! Idempotency keys and the request budget of the orchestration routes (CO7).
//!
//! Decision: the keys live in memory, not in the store. A key only has to outlive a retry (a double click, a client
//! that lost the answer), which is seconds to minutes, and a restart loses nothing a retry could repeat unsafely: the
//! services refuse a repeated transition on their own (`InvalidTransition`). The table is bounded in count
//! ([`MAX_KEYS`]), in key size (the caller checks 128 bytes), in stored answer size ([`MAX_BODY_BYTES`]) and in time
//! ([`TTL_MS`], measured with the injected clock, so a test moves it by hand).
//!
//! Semantics: a key is scoped to the browser session that sent it. A key in flight is `Pending` (a second request is
//! `409`); a finished `2xx` answer is kept and replayed byte for byte; an error answer is not kept, so the key is free
//! again. A request that is dropped before it finishes frees its key ([`Slot`] drops).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dirigent_drivers::ask::Clock;
use sha2::{Digest, Sha256};

/// Most keys held at once, over all browser sessions.
pub const MAX_KEYS: usize = 1024;
/// How long a finished answer stays replayable, in milliseconds (10 minutes).
pub const TTL_MS: i64 = 600_000;
/// Largest answer body that is kept; a larger one is not stored (the answers of these routes are tiny).
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// Length of one request-budget window, in milliseconds.
pub const WINDOW_MS: i64 = 60_000;
/// Mutating requests one browser session may send per window.
pub const MAX_PER_WINDOW: u32 = 120;
/// Most browser sessions the request budget tracks at once.
pub const MAX_OWNERS: usize = 256;

/// A stored answer.
#[derive(Debug, Clone)]
pub struct StoredReply {
    /// The HTTP status.
    pub status: u16,
    /// The JSON bytes.
    pub body: Vec<u8>,
}

/// What `begin` decided.
pub enum Begin {
    /// New key: run the request, then call [`Slot::complete`].
    Fresh(Slot),
    /// The same request finished before: send this answer again.
    Replay(StoredReply),
    /// The key belongs to another request (other body or route).
    Reused,
    /// The same request is still running.
    Busy,
    /// The table is full.
    Full,
}

enum State {
    Pending,
    Done(StoredReply),
}

struct Entry {
    fingerprint: String,
    state: State,
    at_ms: i64,
}

#[derive(Default)]
struct Tables {
    keys: HashMap<(String, String), Entry>,
    windows: HashMap<String, (i64, u32)>,
}

/// The key table and the request budget.
pub struct Idem {
    clock: Arc<dyn Clock>,
    tables: Mutex<Tables>,
}

/// An open key. Dropping it without [`Slot::complete`] frees the key.
pub struct Slot {
    idem: Arc<Idem>,
    key: (String, String),
    done: bool,
}

impl Slot {
    /// Stores the answer of the request under the key.
    pub fn complete(mut self, reply: StoredReply) {
        self.done = true;
        let mut tables = self.idem.lock();
        if reply.status / 100 != 2 || reply.body.len() > MAX_BODY_BYTES {
            tables.keys.remove(&self.key);
            return;
        }
        let at_ms = self.idem.clock.now_ms();
        if let Some(entry) = tables.keys.get_mut(&self.key) {
            entry.state = State::Done(reply);
            entry.at_ms = at_ms;
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.done {
            self.idem.lock().keys.remove(&self.key);
        }
    }
}

impl Idem {
    /// A table whose time comes from `clock`.
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self { clock, tables: Mutex::new(Tables::default()) })
    }

    fn lock(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Number of keys held (tests).
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().keys.len()
    }

    /// `true` when no key is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Looks the key up. `route` and `body` make the fingerprint.
    pub fn begin(self: &Arc<Self>, owner: &str, key: &str, route: &str, body: &[u8]) -> Begin {
        let fingerprint = fingerprint(route, body);
        let now = self.clock.now_ms();
        let id = (owner.to_owned(), key.to_owned());
        let mut tables = self.lock();
        tables.keys.retain(|_, entry| now.saturating_sub(entry.at_ms) < TTL_MS);
        if let Some(entry) = tables.keys.get(&id) {
            if entry.fingerprint != fingerprint {
                return Begin::Reused;
            }
            return match &entry.state {
                State::Pending => Begin::Busy,
                State::Done(reply) => Begin::Replay(reply.clone()),
            };
        }
        if tables.keys.len() >= MAX_KEYS {
            return Begin::Full;
        }
        tables.keys.insert(id.clone(), Entry { fingerprint, state: State::Pending, at_ms: now });
        drop(tables);
        Begin::Fresh(Slot { idem: Arc::clone(self), key: id, done: false })
    }

    /// Counts one mutating request of `owner`; `false` when the budget of the window is used up.
    pub fn allow(&self, owner: &str) -> bool {
        let now = self.clock.now_ms();
        let mut tables = self.lock();
        tables.windows.retain(|_, (start, _)| now.saturating_sub(*start) < WINDOW_MS);
        if !tables.windows.contains_key(owner) && tables.windows.len() >= MAX_OWNERS {
            return false;
        }
        let slot = tables.windows.entry(owner.to_owned()).or_insert((now, 0));
        if slot.1 >= MAX_PER_WINDOW {
            return false;
        }
        slot.1 += 1;
        true
    }
}

/// Hex SHA-256 of the route, a separator and the body.
fn fingerprint(route: &str, body: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(route.as_bytes());
    hasher.update([0]);
    hasher.update(body);
    hasher.finalize().iter().fold(String::with_capacity(64), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;

    struct Manual(AtomicI64);

    impl Clock for Manual {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    fn table() -> (Arc<Idem>, Arc<Manual>) {
        let clock = Arc::new(Manual(AtomicI64::new(1)));
        (Idem::new(clock.clone()), clock)
    }

    fn ok(body: &str) -> StoredReply {
        StoredReply { status: 200, body: body.as_bytes().to_vec() }
    }

    #[test]
    fn replays_the_stored_answer_and_refuses_another_body() {
        let (idem, _) = table();
        let Begin::Fresh(slot) = idem.begin("u", "k", "/r", b"{}") else { panic!("fresh") };
        assert!(matches!(idem.begin("u", "k", "/r", b"{}"), Begin::Busy));
        slot.complete(ok("\"id\""));
        let Begin::Replay(again) = idem.begin("u", "k", "/r", b"{}") else { panic!("replay") };
        assert_eq!(again.body, b"\"id\"");
        assert!(matches!(idem.begin("u", "k", "/r", b"{ }"), Begin::Reused));
        assert!(matches!(idem.begin("u", "k", "/other", b"{}"), Begin::Reused));
        assert!(matches!(idem.begin("v", "k", "/r", b"{ }"), Begin::Fresh(_)));
    }

    #[test]
    fn a_dropped_or_failed_request_frees_the_key_and_the_ttl_expires_it() {
        let (idem, clock) = table();
        let Begin::Fresh(slot) = idem.begin("u", "k", "/r", b"1") else { panic!("fresh") };
        drop(slot);
        let Begin::Fresh(slot) = idem.begin("u", "k", "/r", b"1") else { panic!("fresh again") };
        slot.complete(StoredReply { status: 423, body: Vec::new() });
        assert_eq!(idem.len(), 0);
        let Begin::Fresh(slot) = idem.begin("u", "k", "/r", b"1") else { panic!("fresh third") };
        slot.complete(ok("1"));
        clock.0.store(1 + TTL_MS, Ordering::SeqCst);
        assert!(matches!(idem.begin("u", "k", "/r", b"2"), Begin::Fresh(_)));
    }

    #[test]
    fn the_table_and_the_budget_are_bounded() {
        let (idem, clock) = table();
        let mut held = Vec::new();
        for n in 0..MAX_KEYS {
            let Begin::Fresh(slot) = idem.begin("u", &n.to_string(), "/r", b"") else { panic!("room") };
            held.push(slot);
        }
        assert!(matches!(idem.begin("u", "extra", "/r", b""), Begin::Full));
        for _ in 0..MAX_PER_WINDOW {
            assert!(idem.allow("u"));
        }
        assert!(!idem.allow("u"));
        clock.0.store(1 + WINDOW_MS, Ordering::SeqCst);
        assert!(idem.allow("u"));
    }
}
