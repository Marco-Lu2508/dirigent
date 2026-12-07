//! The event hub: a global sequence, a replay ring and live broadcast for every session event.
//!
//! Publishing assigns the next sequence number, appends to the ring and broadcasts while holding one lock, so every
//! subscriber sees the same order. [`EventHub::subscribe`] takes its replay snapshot and its live receiver under the
//! same lock, so no event can fall between the two.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use dirigent_types::{GlobalEvent, SessionEvent};
use tokio::sync::broadcast;

/// Number of events kept for replay after a reconnect.
pub const RING_CAPACITY: usize = 10_000;

/// Number of events a slow live receiver may fall behind before it is told to resync.
pub const BROADCAST_CAPACITY: usize = 1_024;

/// One sequenced item: a session event or an event outside any session. Both share one counter and one ring.
#[derive(Debug, Clone)]
pub enum Envelope {
    /// An event of one session.
    Session(SessionEvent),
    /// An event outside any session (projects, scripts, settings, history, catalog, agent services).
    Global(GlobalEvent),
    /// An event that only the session `owner` (its token hash) may receive, such as a content search stream.
    Scoped {
        /// Token hash of the session that may receive the event.
        owner: String,
        /// The event.
        event: GlobalEvent,
    },
}

/// An envelope with its sequence number.
pub type Stamped = (u64, Envelope);

/// What a new subscriber receives: the replay (if still available) and the live stream from that point on.
#[derive(Debug)]
pub struct Subscription {
    /// Events with a sequence number after the requested resume point, or `None` if that point is older than the
    /// ring (the client must resync). Without a resume point this is an empty list.
    pub replay: Option<Vec<Stamped>>,
    /// Live events published after this subscription was created.
    pub live: broadcast::Receiver<Stamped>,
    /// Sequence number of the latest event at subscription time.
    pub server_seq: u64,
}

#[derive(Debug)]
struct Inner {
    last_seq: u64,
    ring: VecDeque<Stamped>,
}

/// Sequence assignment, replay and live fan-out for session events. `Send + Sync`.
#[derive(Debug)]
pub struct EventHub {
    inner: Mutex<Inner>,
    live: broadcast::Sender<Stamped>,
}

impl EventHub {
    /// A hub whose sequence starts at the current Unix time in milliseconds times 1,000, so sequence numbers never
    /// go backwards across restarts.
    #[must_use]
    pub fn new() -> Self {
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let start = u64::try_from(now_ms).unwrap_or(0).saturating_mul(1_000);
        Self::with_start(start)
    }

    /// A hub whose first event gets `start + 1`. Used by tests to make sequence numbers predictable.
    #[must_use]
    pub fn with_start(start: u64) -> Self {
        let (live, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self { inner: Mutex::new(Inner { last_seq: start, ring: VecDeque::new() }), live }
    }

    /// Assigns the next sequence number to `event`, buffers it, broadcasts it and returns the number.
    pub fn publish(&self, event: SessionEvent) -> u64 {
        self.publish_envelope(Envelope::Session(event))
    }

    /// Assigns the next sequence number to a global event, buffers it, broadcasts it and returns the number.
    /// It takes its number from the same counter as session events, so the client sees no gap.
    pub fn publish_global(&self, event: GlobalEvent) -> u64 {
        self.publish_envelope(Envelope::Global(event))
    }

    /// Assigns the next sequence number to an event that only `owner` (a token hash) may receive. Other connections
    /// skip it, both in replay and live, and still see the sequence advance.
    pub fn publish_for(&self, owner: &str, event: GlobalEvent) -> u64 {
        self.publish_envelope(Envelope::Scoped { owner: owner.to_owned(), event })
    }

    /// Publishes a bulky live-only event (a desktop frame): subscribers get `event` under the next sequence number,
    /// but the replay ring keeps the small `stand_in` under the same number, so ten thousand pictures never sit in
    /// memory and a reconnect never replays stale ones. Nothing is queued when no connection listens.
    pub fn publish_transient(&self, event: GlobalEvent, stand_in: GlobalEvent) -> Option<u64> {
        if self.live.receiver_count() == 0 {
            return None;
        }
        let mut inner = self.lock();
        inner.last_seq += 1;
        let seq = inner.last_seq;
        inner.ring.push_back((seq, Envelope::Global(stand_in)));
        if inner.ring.len() > RING_CAPACITY {
            inner.ring.pop_front();
        }
        let _ = self.live.send((seq, Envelope::Global(event)));
        Some(seq)
    }

    fn publish_envelope(&self, event: Envelope) -> u64 {
        let mut inner = self.lock();
        inner.last_seq += 1;
        let seq = inner.last_seq;
        inner.ring.push_back((seq, event.clone()));
        if inner.ring.len() > RING_CAPACITY {
            inner.ring.pop_front();
        }
        // A send error only means nobody is listening; the event is still buffered for replay.
        let _ = self.live.send((seq, event));
        seq
    }

    /// The sequence number of the latest published event (or the start value if none was published).
    #[must_use]
    pub fn server_seq(&self) -> u64 {
        self.lock().last_seq
    }

    /// Events with sequence numbers after `seq`, or `None` if `seq` is older than the ring holds.
    #[must_use]
    pub fn replay_since(&self, seq: u64) -> Option<Vec<Stamped>> {
        let inner = self.lock();
        replay_from(&inner, seq)
    }

    /// Subscribes to live events, optionally with a replay from `since`. Replay snapshot and live receiver are taken
    /// under the same lock.
    #[must_use]
    pub fn subscribe(&self, since: Option<u64>) -> Subscription {
        let inner = self.lock();
        let replay = since.map_or_else(|| Some(Vec::new()), |seq| replay_from(&inner, seq));
        Subscription { replay, live: self.live.subscribe(), server_seq: inner.last_seq }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // INVARIANT: no code path panics while holding this lock, so it cannot be poisoned; recover the data anyway
        // so a poisoned hub keeps serving instead of crashing every session.
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

/// Replay helper shared by [`EventHub::replay_since`] and [`EventHub::subscribe`]. The ring holds consecutive
/// sequence numbers, so the first event after `seq` is found by binary search.
fn replay_from(inner: &Inner, seq: u64) -> Option<Vec<Stamped>> {
    let Some(&(first, _)) = inner.ring.front() else {
        // Nothing buffered: only a client already at the latest sequence can continue without a resync.
        return if seq >= inner.last_seq { Some(Vec::new()) } else { None };
    };
    if seq.saturating_add(1) < first {
        return None;
    }
    let start = inner.ring.partition_point(|(s, _)| *s <= seq);
    Some(inner.ring.iter().skip(start).cloned().collect())
}
