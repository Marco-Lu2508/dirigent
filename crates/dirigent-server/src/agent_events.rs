//! Fan-in of every driver's `agent_events()` into `GlobalEvent::Agent`.
//!
//! The task subscribes to a driver's broadcast before it reads anything, so no event slips between a snapshot and
//! the first live event. When the receiver lags, events were lost: the task publishes a resync (the whole roster
//! when the driver can list it, plus refetch hints for schedules and models) instead of guessing the missed delta.

use std::sync::Arc;

use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse};
use dirigent_types::{AgentEvent, AgentEventKind, GlobalEvent};
use tokio::sync::broadcast::{Receiver, error::RecvError};

use crate::app::AppState;
use crate::hub::EventHub;

/// Starts one forwarding task per driver that offers agent events. Tasks end when the driver's channel closes or the
/// hub is gone.
pub(crate) fn spawn(state: &AppState) {
    for driver in state.sessions.drivers() {
        // Subscribe here, synchronously, before any task runs and before any snapshot is read.
        if let Some(events) = driver.agent_events() {
            tokio::spawn(forward(driver, events, Arc::downgrade(&state.hub)));
        }
    }
}

async fn forward(
    driver: Arc<dyn AgentDriver>,
    mut events: Receiver<AgentEvent>,
    hub: std::sync::Weak<EventHub>,
) {
    let agent_id = driver.info().id.clone();
    loop {
        let published = match events.recv().await {
            Ok(mut event) => {
                // The server knows which driver sent it; a driver cannot speak for another agent.
                event.agent_id = agent_id.clone();
                vec![event]
            }
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(agent = %agent_id, missed, "agent events lagged; resynchronising clients");
                resync(driver.as_ref()).await
            }
            Err(RecvError::Closed) => return,
        };
        let Some(hub) = hub.upgrade() else { return };
        for event in published {
            hub.publish_global(GlobalEvent::Agent(event));
        }
    }
}

/// The events that bring a client back in step after missed events.
async fn resync(driver: &dyn AgentDriver) -> Vec<AgentEvent> {
    let agent_id = driver.info().id.clone();
    let make = |kind| AgentEvent { agent_id: agent_id.clone(), kind };
    let mut out = Vec::new();
    // The receiver is already subscribed, so events after this point arrive normally.
    if let Ok(AgentResponse::Roster(entries)) = driver.agent_request(None, AgentRequest::Roster).await {
        out.push(make(AgentEventKind::RosterUpdated { changed: entries, removed: Vec::new(), resync: true }));
    }
    out.push(make(AgentEventKind::SchedulesChanged));
    out.push(make(AgentEventKind::ModelCatalogChanged));
    out
}
