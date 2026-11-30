//! The `attach` response: a snapshot of the session plus the replay status.
//!
//! Messages and children stay raw so one malformed row never fails the whole frame; the mapper decodes each
//! message alone. Unknown fields are ignored.

use serde::Deserialize;
use serde_json::Value;

use super::payload::{ConnectionStateWire, ReplayInfo, ResumeCursor, SummaryWire};

/// The snapshot inside an attach response (`DaemonSessionSnapshot`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SnapshotWire {
    /// Worker id of the session.
    pub active_session_id: String,
    /// The session's list row.
    pub summary: SummaryWire,
    /// Connection state: model, thinking level, goal, streaming flag.
    pub state: ConnectionStateWire,
    /// Messages of the window, oldest first, raw.
    pub messages: Vec<Value>,
    /// Sub-agent rows, raw.
    pub children: Vec<Value>,
    /// Cursor of the last event the snapshot includes.
    pub last_event_cursor: ResumeCursor,
    /// Set when the window leaves earlier history out (`windowed_snapshot`).
    pub history_before_entry_id: Option<String>,
}

impl SnapshotWire {
    /// Whether the agent is streaming right now (`state.isStreaming` or `summary.isStreaming`).
    #[must_use]
    pub fn is_streaming(&self) -> bool {
        self.state.is_streaming || self.summary.is_streaming
    }
}

/// The `data` of an `attach` response.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AttachData {
    /// Worker id of the session.
    pub active_session_id: String,
    /// Whether events after the sent cursor were replayed.
    pub replay: ReplayInfo,
    /// The snapshot.
    pub snapshot: SnapshotWire,
}
