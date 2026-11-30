//! Daemon-wide frames (roster, hello, schedules, catalog) and the agent binding of a session.

use dirigent_types::{
    AgentBinding, AgentEventKind, AgentRuntimeStatus, RosterEntry, RosterStatus, SessionId,
};
use serde_json::Value;

use super::MapState;
use crate::wire::inbound::RosterUpdate;
use crate::wire::payload::{Hello, RosterEntryWire};

/// A daemon-wide frame that Dirigent maps to an agent event.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentFrame {
    /// The `daemon_hello` that opened the connection.
    Hello(Hello),
    /// A roster change or resync.
    Roster(RosterUpdate),
    /// Heartbeats changed; the UI re-reads them.
    HeartbeatsChanged,
    /// The model catalog changed.
    ModelCatalogChanged,
}

/// Maps a daemon-wide frame to an agent event. `None` for frames that carry nothing Dirigent shows.
#[must_use]
pub fn map_agent_frame(frame: &AgentFrame) -> Option<AgentEventKind> {
    match frame {
        AgentFrame::Hello(hello) => Some(AgentEventKind::Status(AgentRuntimeStatus {
            connected: true,
            version: hello.app_version.clone(),
            features: Vec::new(),
            message: None,
        })),
        AgentFrame::Roster(update) => Some(AgentEventKind::RosterUpdated {
            changed: update.changed.iter().map(roster_entry).collect(),
            removed: update.removed.clone(),
            resync: update.resync,
        }),
        // Dirigent has no separate heartbeat event; the schedules event tells the UI to refetch.
        AgentFrame::HeartbeatsChanged => Some(AgentEventKind::SchedulesChanged),
        AgentFrame::ModelCatalogChanged => Some(AgentEventKind::ModelCatalogChanged),
    }
}

/// One roster row. Fields the row does not carry stay empty rather than being guessed.
fn roster_entry(row: &RosterEntryWire) -> RosterEntry {
    let summary = row.summary.as_ref();
    let text = |key: &str| summary.and_then(|s| s.get(key)).and_then(Value::as_str).map(str::to_owned);
    RosterEntry {
        key: row.agent_id.clone(),
        name: row.status_label.clone().unwrap_or_else(|| row.agent_id.clone()),
        status: roster_status(&row.status),
        activity: text("activity").unwrap_or_default(),
        cwd: text("cwd"),
        parent_key: None,
        depth: 0,
        model: None,
        last_activity_at_ms: None,
        handle: text("activeSessionId"),
        resume_path: text("sessionFile"),
        session: None::<SessionId>,
    }
}

fn roster_status(status: &str) -> RosterStatus {
    match status {
        "running" => RosterStatus::Running,
        "idle" => RosterStatus::Idle,
        "inactive" => RosterStatus::Inactive,
        _ => RosterStatus::Other,
    }
}

/// The binding Dirigent stores for a session: how to find and re-attach the Prime session again.
#[must_use]
pub fn binding(state: &MapState, handle: &str, session_file: Option<&str>) -> AgentBinding {
    AgentBinding {
        agent_session_id: state.agent_session_id.clone(),
        handle: Some(handle.to_owned()),
        resume_path: session_file.map(str::to_owned),
        cursor: Some(state.cursor()),
    }
}
