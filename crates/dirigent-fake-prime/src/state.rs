//! Shared in-memory state of the fake daemon: sessions, heartbeats and the
//! broadcast channel that carries pushed frames to every connection.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::scenario::Scenario;

/// Capacity of the broadcast channel. A connection that lags past it skips frames.
const BROADCAST_CAPACITY: usize = 4096;

/// A frame pushed from the daemon to connections, filtered per connection on delivery.
#[derive(Debug, Clone)]
pub enum ConnEvent {
    /// Sent to every connection.
    All(Value),
    /// Sent to connections subscribed to the roster.
    Roster(Value),
    /// Sent to connections attached to the named active session.
    Session(String, Value),
    /// Closes every connection.
    Drop,
}

/// One scripted session, as Prime keeps it for a worker.
#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    clippy::struct_field_names,
    reason = "fields mirror Prime's session summary"
)]
pub struct Session {
    /// Active (worker) id, the key clients use.
    pub active_id: String,
    /// Stable session id.
    pub session_id: String,
    /// Unique daemon-wide name, if the client gave one.
    pub name: Option<String>,
    /// Working directory from `create`.
    pub cwd: String,
    /// `live` or `archived` (after kill).
    pub lifecycle: String,
    /// Whether a turn is running.
    pub running: bool,
    /// Whether the session was killed.
    pub killed: bool,
    /// Event generation; changes on `Restart { new_generation: true }`.
    pub generation: String,
    /// Last event sequence sent for this session.
    pub sequence: u64,
    /// Thinking level.
    pub thinking_level: String,
    /// Model id last set.
    pub model_id: Option<String>,
    /// Current goal, if any.
    pub goal: Option<Value>,
    /// Transcript: user and assistant messages, in order.
    pub messages: Vec<Value>,
    /// Index of the next turn script to play.
    pub turn_index: usize,
    /// Whether the family scenario has been emitted for this session.
    pub family_emitted: bool,
    /// Set by abort and manual compaction; a plain prompt is refused until cleared.
    pub suspended: bool,
    /// Bumped whenever a turn starts, aborts or is replaced; stale turn tasks stop.
    pub turn_token: u64,
    /// Messages queued while a turn runs (prompts and steers), in arrival order.
    pub queued: Vec<String>,
    /// Creation time as RFC 3339.
    pub created: String,
}

/// All sessions and heartbeats of the fake.
#[derive(Debug, Default)]
pub struct State {
    /// Sessions keyed by active id.
    pub sessions: BTreeMap<String, Session>,
    /// Heartbeat jobs keyed by job id.
    pub heartbeats: BTreeMap<String, Value>,
    /// Counter for generated ids.
    pub counter: u64,
}

impl State {
    /// Returns the next value of the id counter.
    pub fn next_counter(&mut self) -> u64 {
        self.counter += 1;
        self.counter
    }
}

/// Injected behaviour that applies to the next messages.
#[derive(Debug, Default)]
pub struct Control {
    /// The next outgoing message is written as invalid JSON.
    pub malformed_next: bool,
    /// Every command response waits this long before it is written.
    pub slow: Duration,
    /// Events for the next attach: `(fresh, stale)`, see `Fault::AroundNextAttach`.
    pub after_attach: Option<(Value, Value)>,
}

/// State shared by the accept loop, every connection and the test handle.
#[derive(Debug)]
pub struct Shared {
    /// Socket path the server listens on; reported in `daemon_hello`.
    pub socket: PathBuf,
    /// Sessions and heartbeats.
    pub state: Mutex<State>,
    /// Injected faults.
    pub control: Mutex<Control>,
    /// Push channel to connections.
    pub events: broadcast::Sender<ConnEvent>,
    /// Every parsed command, in arrival order.
    pub received: Mutex<Vec<Value>>,
    /// The scripted content.
    pub scenario: Scenario,
}

impl Shared {
    /// Creates the shared state for a scenario and socket path.
    pub fn new(scenario: Scenario, socket: PathBuf) -> Self {
        let (events, _) = broadcast::channel(BROADCAST_CAPACITY);
        let mut state = State::default();
        for job in &scenario.heartbeats {
            if let Some(id) = job.get("id").and_then(Value::as_str) {
                state.heartbeats.insert(id.to_owned(), job.clone());
            }
        }
        Self {
            socket,
            state: Mutex::new(state),
            control: Mutex::new(Control::default()),
            events,
            received: Mutex::new(Vec::new()),
            scenario,
        }
    }

    /// Sends one `session_event` for an active session, with the next gap-free sequence.
    ///
    /// The sequence is assigned and the frame sent under the state lock, so
    /// concurrent producers cannot reorder one session's events.
    pub fn emit_session(&self, active: &str, event: Value) {
        let mut st = lock(&self.state);
        let Some(session) = st.sessions.get_mut(active) else {
            return;
        };
        session.sequence += 1;
        let sequence = session.sequence;
        let mut frame = json!({
            "type": "session_event",
            "activeSessionId": active,
            "meta": {
                "activeSessionId": active,
                "cursor": {"generation": session.generation, "sequence": sequence},
                "emittedAt": now_rfc3339(),
                "id": format!("{active}:{sequence}"),
                "protocol": {"name": "prime-agent.daemon", "version": 7},
                "sequence": sequence,
            },
        });
        frame["event"] = event;
        let _ = self.events.send(ConnEvent::Session(active.to_string(), frame));
    }

    /// Sends a frame to the connections that match `event`.
    pub fn broadcast(&self, event: ConnEvent) {
        let _ = self.events.send(event);
    }
}

/// Reads a string field from a command object, or an empty string.
pub fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// Locks a mutex, recovering the data if another thread panicked while holding it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Current time as RFC 3339, the format Prime uses for `emittedAt`.
pub fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}
