//! Server frames (everything the daemon sends). Dispatch is on the frame `type`. Unknown types become `Other`
//! with the type kept. Known frames with mistyped fields are an error for that line only.

use serde::Deserialize;
use serde_json::Value;

use super::WireError;
use super::event::{EventWire, parse_event};
use super::payload::{ErrorInfo, EventMeta, Hello, RosterEntryWire};

/// A server frame.
// `SessionEvent` carries a whole message by value; boxing it would change the public field types.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Inbound {
    /// `daemon_hello`, the first frame on every connection.
    Hello(Hello),
    /// A response to a command, matched by `id`.
    Response(Response),
    /// `session_event`: one event of one session.
    SessionEvent(SessionEventFrame),
    /// `roster_update`.
    RosterUpdate(RosterUpdate),
    /// `heartbeats_changed`.
    HeartbeatsChanged,
    /// `model_catalog_changed`.
    ModelCatalogChanged,
    /// `session_binding`: the session moved to a new worker id.
    SessionBinding(SessionBinding),
    /// `session_closed`.
    SessionClosed(SessionClosed),
    /// `session_replaced`, with the raw payload.
    SessionReplaced(Value),
    /// `session_resynced`, with the raw payload.
    SessionResynced(Value),
    /// `session_snapshot_begin`, with the raw payload.
    SnapshotBegin(Value),
    /// `session_snapshot_chunk`, with the raw payload.
    SnapshotChunk(Value),
    /// `session_snapshot_end`, with the raw payload.
    SnapshotEnd(Value),
    /// `session_snapshot_failed`, with the raw payload.
    SnapshotFailed(Value),
    /// `session_list_item`, with the raw payload.
    SessionListItem(Value),
    /// `session_list_progress`, with the raw payload.
    SessionListProgress(Value),
    /// `daemon_closing`: the daemon is going away.
    DaemonClosing(DaemonClosing),
    /// A frame type this mirror does not know. The type is kept; the full frame is available from the caller.
    Other {
        /// Wire type of the frame, or empty when it had none.
        kind: String,
    },
}

/// A command response.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// Envelope id of the command this answers.
    pub id: Option<String>,
    /// Command type the response is for.
    pub command: String,
    /// Whether the command succeeded.
    pub success: bool,
    /// Response data, raw.
    pub data: Value,
    /// Error text on failure.
    pub error: Option<String>,
    /// Typed refusal on failure.
    pub error_info: Option<ErrorInfo>,
}

/// One session event with its metadata. The event is decoded with [`parse_event`].
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEventFrame {
    /// Worker id of the session.
    pub active_session_id: String,
    /// The decoded event.
    pub event: EventWire,
    /// Sequence and cursor.
    pub meta: EventMeta,
}

/// A roster update: changed rows, removed agent ids, and whether the daemon asks for a full resync.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RosterUpdate {
    /// Rows that changed.
    pub changed: Vec<RosterEntryWire>,
    /// Agent ids that were removed.
    pub removed: Vec<String>,
    /// Whether the client should take a full snapshot.
    pub resync: bool,
}

/// A worker id change.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionBinding {
    /// Worker id before the change.
    pub previous_active_session_id: String,
    /// Worker id after the change.
    pub active_session_id: String,
    /// Session id.
    pub session_id: Option<String>,
    /// Session file.
    pub session_file: Option<String>,
}

/// A session that closed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionClosed {
    /// Worker id of the session.
    pub active_session_id: String,
    /// `killed`, `shutdown`, `completed`, `replaced` or `update`.
    pub reason: String,
}

/// The daemon's shutdown notice.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DaemonClosing {
    /// `shutdown` or `update`.
    pub reason: String,
}

/// Parses one line of JSONL from the daemon. Never panics.
///
/// # Errors
///
/// Returns [`WireError::NotJson`] for a line that is not JSON, and [`WireError::Malformed`] for a known frame
/// whose fields have the wrong type. Unknown frame types return `Ok(Inbound::Other { .. })`.
pub fn parse_line(line: &str) -> Result<Inbound, WireError> {
    let v: Value = serde_json::from_str(line).map_err(|e| WireError::NotJson(e.to_string()))?;
    let kind = v.get("type").and_then(Value::as_str).unwrap_or_default();
    match kind {
        "daemon_hello" => de(&v, "daemon_hello").map(Inbound::Hello),
        "response" => response(&v).map(Inbound::Response),
        "session_event" => session_event(&v).map(Inbound::SessionEvent),
        "roster_update" => roster_update(&v).map(Inbound::RosterUpdate),
        "heartbeats_changed" => Ok(Inbound::HeartbeatsChanged),
        "model_catalog_changed" => Ok(Inbound::ModelCatalogChanged),
        "session_binding" => de(&v, "session_binding").map(Inbound::SessionBinding),
        "session_closed" => de(&v, "session_closed").map(Inbound::SessionClosed),
        "session_replaced" => Ok(Inbound::SessionReplaced(v)),
        "session_resynced" => Ok(Inbound::SessionResynced(v)),
        "session_snapshot_begin" => Ok(Inbound::SnapshotBegin(v)),
        "session_snapshot_chunk" => Ok(Inbound::SnapshotChunk(v)),
        "session_snapshot_end" => Ok(Inbound::SnapshotEnd(v)),
        "session_snapshot_failed" => Ok(Inbound::SnapshotFailed(v)),
        "session_list_item" => Ok(Inbound::SessionListItem(v)),
        "session_list_progress" => Ok(Inbound::SessionListProgress(v)),
        "daemon_closing" => de(&v, "daemon_closing").map(Inbound::DaemonClosing),
        _ => Ok(Inbound::Other { kind: kind.to_owned() }),
    }
}

fn de<T: serde::de::DeserializeOwned>(v: &Value, what: &'static str) -> Result<T, WireError> {
    serde_json::from_value(v.clone()).map_err(|e| WireError::Malformed { what, reason: e.to_string() })
}

fn response(v: &Value) -> Result<Response, WireError> {
    let error_info = match v.get("errorInfo") {
        Some(info) if !info.is_null() => Some(de::<ErrorInfo>(info, "errorInfo")?),
        _ => None,
    };
    Ok(Response {
        id: v.get("id").and_then(Value::as_str).map(str::to_owned),
        command: v.get("command").and_then(Value::as_str).unwrap_or_default().to_owned(),
        success: v.get("success").and_then(Value::as_bool).unwrap_or(false),
        data: v.get("data").cloned().unwrap_or(Value::Null),
        error: v.get("error").and_then(Value::as_str).map(str::to_owned),
        error_info,
    })
}

fn session_event(v: &Value) -> Result<SessionEventFrame, WireError> {
    let event = v
        .get("event")
        .ok_or_else(|| WireError::Malformed { what: "session_event", reason: "missing event".into() })?;
    let meta: EventMeta = match v.get("meta") {
        Some(m) => de(m, "session_event.meta")?,
        None => EventMeta::default(),
    };
    Ok(SessionEventFrame {
        active_session_id: v.get("activeSessionId").and_then(Value::as_str).unwrap_or_default().to_owned(),
        event: parse_event(event),
        meta,
    })
}

fn roster_update(v: &Value) -> Result<RosterUpdate, WireError> {
    let changed = match v.get("changed") {
        Some(c) => de(c, "roster_update.changed")?,
        None => Vec::new(),
    };
    let removed = match v.get("removed") {
        Some(r) => de(r, "roster_update.removed")?,
        None => Vec::new(),
    };
    Ok(RosterUpdate { changed, removed, resync: v.get("resync").and_then(Value::as_bool).unwrap_or(false) })
}
