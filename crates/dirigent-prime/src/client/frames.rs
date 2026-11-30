//! Frames the client hands to its users.

use serde_json::Value;

use crate::wire::inbound::{DaemonClosing, RosterUpdate, SessionBinding, SessionClosed, SessionEventFrame};

/// A frame for one session, in the order the daemon sent it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum SessionFrame {
    /// A session event with sequence and cursor.
    Event(Box<SessionEventFrame>),
    /// The session moved to another worker id; re-attach there.
    Binding(SessionBinding),
    /// The session closed.
    Closed(SessionClosed),
    /// `session_replaced`, raw.
    Replaced(Value),
    /// `session_resynced`, raw.
    Resynced(Value),
    /// A snapshot stream frame (`begin`, `chunk`, `end` or `failed`), raw.
    Snapshot {
        /// Which stage the frame belongs to.
        stage: &'static str,
        /// The frame as sent.
        payload: Value,
    },
    /// The receiver was too slow: frames were dropped after this point until it caught up. Re-attach and take the
    /// snapshot. Sent once per overflow.
    Lagged,
}

/// A daemon-wide frame.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AgentFrame {
    /// `roster_update`.
    Roster(RosterUpdate),
    /// `heartbeats_changed`.
    HeartbeatsChanged,
    /// `model_catalog_changed`.
    ModelCatalogChanged,
    /// `daemon_closing`.
    Closing(DaemonClosing),
    /// `session_list_item`, raw.
    ListItem(Value),
    /// `session_list_progress`, raw.
    ListProgress(Value),
    /// The client reconnected; the roster subscription was renewed. Take a fresh roster snapshot.
    Reconnected {
        /// The new connection generation.
        generation: u64,
    },
}
