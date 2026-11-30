//! Per-session channels and the overflow rule.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use tokio::sync::mpsc;

use serde_json::Value;

use super::{AgentFrame, SessionFrame, Shared};
use crate::wire::Inbound;

/// One registered session channel. Aliases (after a `session_binding`) share the flag.
#[derive(Clone)]
struct Slot {
    tx: mpsc::Sender<SessionFrame>,
    lagged: Arc<AtomicBool>,
}

/// Active session id to channel.
#[derive(Default)]
pub(crate) struct Registry {
    slots: HashMap<String, Slot>,
}

impl Registry {
    pub(crate) fn insert(&mut self, id: &str, tx: mpsc::Sender<SessionFrame>) {
        self.slots.insert(id.to_owned(), Slot { tx, lagged: Arc::new(AtomicBool::new(false)) });
    }

    /// Makes `new_id` deliver to the channel of `old_id`, so frames of a re-bound session are not lost.
    pub(crate) fn alias(&mut self, old_id: &str, new_id: &str) {
        if let Some(slot) = self.slots.get(old_id).cloned() {
            self.slots.insert(new_id.to_owned(), slot);
        }
    }

    /// Delivers a frame without ever waiting. The last channel slot is reserved for one `Lagged`: when only it is
    /// left, `Lagged` takes it and later frames are dropped until the receiver makes room again.
    pub(crate) fn deliver(&mut self, id: &str, frame: SessionFrame) {
        let Some(slot) = self.slots.get(id) else {
            return;
        };
        if slot.tx.is_closed() {
            self.slots.remove(id);
        } else if slot.tx.capacity() > 1 {
            slot.lagged.store(false, Ordering::Relaxed);
            let _ = slot.tx.try_send(frame);
        } else if !slot.lagged.swap(true, Ordering::Relaxed) {
            let _ = slot.tx.try_send(SessionFrame::Lagged);
        }
    }
}

/// Sends one non-response frame to the session channel or the daemon-wide broadcast it belongs to.
pub(crate) fn dispatch(shared: &Shared, inbound: Inbound) {
    let agent = |frame| {
        let _ = shared.agent.send(frame);
    };
    let mut sessions = shared.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    match inbound {
        Inbound::SessionEvent(frame) => {
            let id = frame.active_session_id.clone();
            sessions.deliver(&id, SessionFrame::Event(Box::new(frame)));
        }
        Inbound::SessionBinding(binding) => {
            sessions.alias(&binding.previous_active_session_id, &binding.active_session_id);
            let id = binding.previous_active_session_id.clone();
            sessions.deliver(&id, SessionFrame::Binding(binding));
        }
        Inbound::SessionClosed(closed) => {
            let id = closed.active_session_id.clone();
            sessions.deliver(&id, SessionFrame::Closed(closed));
        }
        Inbound::SessionReplaced(v) => sessions.deliver(&session_of(&v), SessionFrame::Replaced(v)),
        Inbound::SessionResynced(v) => sessions.deliver(&session_of(&v), SessionFrame::Resynced(v)),
        Inbound::SnapshotBegin(v) => snapshot(&mut sessions, "begin", v),
        Inbound::SnapshotChunk(v) => snapshot(&mut sessions, "chunk", v),
        Inbound::SnapshotEnd(v) => snapshot(&mut sessions, "end", v),
        Inbound::SnapshotFailed(v) => snapshot(&mut sessions, "failed", v),
        Inbound::RosterUpdate(update) => agent(AgentFrame::Roster(update)),
        Inbound::HeartbeatsChanged => agent(AgentFrame::HeartbeatsChanged),
        Inbound::ModelCatalogChanged => agent(AgentFrame::ModelCatalogChanged),
        Inbound::DaemonClosing(closing) => agent(AgentFrame::Closing(closing)),
        Inbound::SessionListItem(v) => agent(AgentFrame::ListItem(v)),
        Inbound::SessionListProgress(v) => agent(AgentFrame::ListProgress(v)),
        Inbound::Hello(_) | Inbound::Response(_) | Inbound::Other { .. } => {}
    }
}

fn snapshot(sessions: &mut Registry, stage: &'static str, payload: Value) {
    let id = session_of(&payload);
    sessions.deliver(&id, SessionFrame::Snapshot { stage, payload });
}

/// The worker id a raw session frame names, at the top level or inside its snapshot.
fn session_of(frame: &Value) -> String {
    frame
        .get("activeSessionId")
        .or_else(|| frame.get("snapshot").and_then(|s| s.get("activeSessionId")))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
