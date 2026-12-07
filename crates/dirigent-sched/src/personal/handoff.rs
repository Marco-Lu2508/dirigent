//! Hand-off of a personal conversation to a new session of the brain.
//!
//! Only the conversation kind exists. A task hand-off needs the kanban crate, which the plan does not yet name
//! (open question Q2), so it has no variant here and the route answers `400` until Q2 is decided.

use dirigent_drivers::{AgentDriver, DriverError, StartSession};

use super::{Kind, PersonalAgent, PersonalStore, TimelineEntry};
use crate::SchedError;

/// What a personal agent hands over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandOff {
    /// A new conversation session of the brain, in `cwd`. The caller validates `cwd`.
    Conversation {
        /// Working directory of the new session.
        cwd: String,
        /// Optional title, kept in the timeline entry.
        title: Option<String>,
    },
}

/// Result of a hand-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandOffReport {
    /// Identifier of the new session of the brain.
    pub session_id: String,
    /// The `hand_off` timeline entry that names the session.
    pub entry: TimelineEntry,
}

/// Starts a new session of the brain for the hand-off and records a `hand_off` timeline entry that names it.
/// `driver` must be the driver of `agent.brain`.
///
/// The session handle is dropped after the id is read; the server keeps the session alive through its own registry.
///
/// # Errors
///
/// Fails with [`SchedError::Driver`] if the session cannot start or reports no session id, or with a store error.
pub async fn hand_off(
    store: &PersonalStore,
    driver: &dyn AgentDriver,
    agent: &PersonalAgent,
    target: HandOff,
) -> Result<HandOffReport, SchedError> {
    match target {
        HandOff::Conversation { cwd, title } => {
            let mut params = StartSession::new(&cwd);
            params.profile = agent.brain.profile.clone();
            let handle = driver.start_session(params).await?;
            let session_id = handle
                .agent_session_id
                .clone()
                .ok_or_else(|| DriverError::Protocol("agent returned no session id".into()))?;
            drop(handle);
            let body = serde_json::json!({
                "kind": "conversation",
                "session_id": session_id,
                "cwd": cwd,
                "title": title,
            })
            .to_string();
            let entry = store.append(&agent.id, Kind::HandOff, &body)?;
            Ok(HandOffReport { session_id, entry })
        }
    }
}
