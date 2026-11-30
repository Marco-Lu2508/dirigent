//! Failure modes the fake can inject while a test is running.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::state::{ConnEvent, Shared, lock};

/// A failure the fake can inject into the running daemon.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// Closes every client connection. The daemon keeps its sessions.
    DropConnections,
    /// Sends `daemon_closing {reason: "update"}`, closes every connection, and
    /// (with `new_generation`) moves every session to a new event generation.
    Restart {
        /// Whether the event generation changes, so older cursors are refused.
        new_generation: bool,
    },
    /// Moves a session to a new active id and sends `session_binding` to its attached clients.
    Rebind {
        /// The active id the session has now; it is replaced by `<id>r`.
        active_session_id: String,
    },
    /// Sends `daemon_closing {reason}` to every client.
    Closing {
        /// `shutdown` or `update`, as Prime uses them.
        reason: String,
    },
    /// Kills one session's worker: the session is archived and `session_closed` is sent.
    KillWorker {
        /// The session to kill.
        active_session_id: String,
    },
    /// The next outgoing message is not valid JSON.
    MalformedNextMessage,
    /// Every command response waits this long before it is written.
    SlowReplies(Duration),
    /// Right after the next successful `attach`, sends `stale` numbered with the session's current last sequence
    /// (at or below the snapshot's `lastEventSequence`), then `fresh` with the next sequence. Both are event
    /// objects (`{"type": ...}`); a client must drop the first and map the second.
    AroundNextAttach {
        /// Event sent with the next sequence.
        fresh: Value,
        /// Event sent again with the snapshot's last sequence.
        stale: Value,
    },
}

impl Fault {
    pub(crate) async fn apply(self, shared: &Arc<Shared>) {
        match self {
            Fault::DropConnections => send_drop(shared),
            Fault::Restart { new_generation } => {
                if new_generation {
                    let mut st = lock(&shared.state);
                    let generation = format!("gen{:08x}", st.next_counter());
                    for session in st.sessions.values_mut() {
                        session.generation.clone_from(&generation);
                    }
                }
                let _ =
                    shared.events.send(ConnEvent::All(json!({"type": "daemon_closing", "reason": "update"})));
                send_drop(shared);
            }
            Fault::Rebind { active_session_id } => rebind(shared, &active_session_id),
            Fault::Closing { reason } => {
                let _ =
                    shared.events.send(ConnEvent::All(json!({"type": "daemon_closing", "reason": reason})));
            }
            Fault::KillWorker { active_session_id } => {
                close_session(shared, &active_session_id, "killed");
            }
            Fault::MalformedNextMessage => lock(&shared.control).malformed_next = true,
            Fault::SlowReplies(delay) => lock(&shared.control).slow = delay,
            Fault::AroundNextAttach { fresh, stale } => {
                lock(&shared.control).after_attach = Some((fresh, stale));
            }
        }
        tokio::task::yield_now().await;
    }
}

fn send_drop(shared: &Shared) {
    let _ = shared.events.send(ConnEvent::Drop);
}

/// Renames a session's active id and tells its attached clients to re-attach.
fn rebind(shared: &Shared, active: &str) {
    let new_id = format!("{active}r");
    let session_id = {
        let mut st = lock(&shared.state);
        let Some(mut session) = st.sessions.remove(active) else {
            return;
        };
        session.active_id.clone_from(&new_id);
        let session_id = session.session_id.clone();
        st.sessions.insert(new_id.clone(), session);
        session_id
    };
    let frame: Value = json!({
        "type": "session_binding",
        "previousActiveSessionId": active,
        "activeSessionId": new_id,
        "sessionId": session_id,
    });
    let _ = shared.events.send(ConnEvent::Session(active.to_string(), frame));
}

/// Marks a session closed and sends `session_closed` to its attached clients.
pub(crate) fn close_session(shared: &Shared, active: &str, reason: &str) {
    {
        let mut st = lock(&shared.state);
        let Some(session) = st.sessions.get_mut(active) else {
            return;
        };
        session.killed = true;
        session.lifecycle = "archived".to_string();
        session.running = false;
    }
    let frame = json!({
        "type": "session_closed",
        "activeSessionId": active,
        "reason": reason,
    });
    let _ = shared.events.send(ConnEvent::Session(active.to_string(), frame));
    let _ = shared.events.send(ConnEvent::All(json!({"type": "heartbeats_changed"})));
}
