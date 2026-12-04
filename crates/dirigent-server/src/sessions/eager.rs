//! Sessions of agents that start before the session exists: the sign-in and container errors are the answer of the
//! create request, and the picks the user made last time are applied before the session is announced as usable.

use std::time::Duration;

use dirigent_acp::apply_picks;
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_protocol::api::ErrorCode;
use dirigent_types::{
    AgentCapabilities, AgentId, SessionControls, SessionEventKind, SessionId, SessionState,
};
use tokio::sync::{mpsc, oneshot};

use super::{SessionManager, blocking};
use crate::error::HttpError;

/// How long the driver may take to report `Idle` after its start returned.
const IDLE_WAIT: Duration = Duration::from_secs(30);
/// How long one stored pick may take to be accepted.
const PICK_WAIT: Duration = Duration::from_secs(10);

/// A driver that has started: its channels, and the events that came before the session was announced.
pub(super) struct Started {
    pub(super) capabilities: AgentCapabilities,
    pub(super) agent_session_id: Option<String>,
    pub(super) commands: mpsc::Sender<SessionCommand>,
    /// Events already taken from the driver, in order; stored after `Created`.
    pub(super) early: Vec<SessionEventKind>,
    pub(super) events: mpsc::Receiver<SessionEventKind>,
}

/// The HTTP error of a failed start: a sign-in names the agent, anything else keeps the driver's message.
fn start_failure(id: &AgentId, name: &str, err: &DriverError) -> HttpError {
    match err {
        DriverError::AuthRequired { .. } => HttpError::new(
            ErrorCode::AgentAuthRequired,
            format!("the agent {name} ({id}) needs a sign-in first"),
        ),
        DriverError::NotFound(_)
        | DriverError::Spawn(_)
        | DriverError::Exited(_)
        | DriverError::Protocol(_) => {
            tracing::warn!(agent = %id, error = %err, "agent did not start");
            HttpError::new(ErrorCode::AgentUnavailable, err.to_string())
        }
        other => crate::commands::driver_error(other),
    }
}

impl SessionManager {
    /// Starts `driver`, waits until it reports `Idle` and sends the agent's stored picks that it still offers.
    ///
    /// # Errors
    ///
    /// `AgentAuthRequired` when the agent needs a sign-in, `AgentUnavailable` with the driver's message otherwise.
    pub(super) async fn start_eager(
        &self,
        agent_id: &AgentId,
        name: &str,
        driver: &dyn AgentDriver,
        params: StartSession,
    ) -> Result<Started, HttpError> {
        let handle = driver.start_session(params).await.map_err(|err| start_failure(agent_id, name, &err))?;
        let SessionHandle { capabilities, agent_session_id, commands, mut events } = handle;
        let mut early = Vec::new();
        let mut controls: Option<SessionControls> = None;
        let mut idle = false;
        let deadline = tokio::time::Instant::now() + IDLE_WAIT;
        while let Ok(Some(kind)) = tokio::time::timeout_at(deadline, events.recv()).await {
            if let SessionEventKind::ControlsChanged(snapshot) = &kind {
                controls = Some(snapshot.clone());
            }
            let state = match &kind {
                SessionEventKind::StateChanged(state) => Some(state.clone()),
                _ => None,
            };
            early.push(kind);
            match state {
                Some(SessionState::Idle) => {
                    idle = true;
                    break;
                }
                Some(SessionState::Failed { .. } | SessionState::Closed) => break,
                _ => {}
            }
        }
        if let (true, Some(controls)) = (idle, controls) {
            self.apply_stored_picks(agent_id, &controls, &commands).await;
        }
        Ok(Started { capabilities, agent_session_id, commands, early, events })
    }

    /// Sends the stored picks of `agent_id` that `controls` still offers. A pick the agent refuses is skipped.
    async fn apply_stored_picks(
        &self,
        agent_id: &AgentId,
        controls: &SessionControls,
        commands: &mpsc::Sender<SessionCommand>,
    ) {
        let store = std::sync::Arc::clone(self.store());
        let agent = agent_id.clone();
        let picks = match blocking(move || store.default_picks(&agent)).await {
            Ok(picks) => picks,
            Err(err) => {
                tracing::warn!(agent = %agent_id, error = %err.0.message, "could not read the stored picks");
                return;
            }
        };
        for (control_id, value) in apply_picks(&picks, controls) {
            let (reply, answer) = oneshot::channel();
            if commands
                .send(SessionCommand::SetControl { control_id: control_id.clone(), value, reply })
                .await
                .is_err()
            {
                return;
            }
            match tokio::time::timeout(PICK_WAIT, answer).await {
                Ok(Ok(Ok(()))) => {}
                other => {
                    tracing::debug!(agent = %agent_id, control = %control_id, ?other, "stored pick not applied");
                }
            }
        }
    }

    /// Runs a session whose driver started in [`SessionManager::start_eager`]: records its capabilities and
    /// forwards its events, the early ones first.
    pub(super) async fn run_started(self: std::sync::Arc<Self>, id: SessionId, started: Started) {
        let Started { capabilities, agent_session_id, early, events, .. } = started;
        let Some(lock) = self.lock_of(&id) else { return };
        if let Some(state) = self.server_state() {
            crate::lifecycle::on_driver_started(&state, &id, capabilities, agent_session_id).await;
        }
        self.forward(id, lock, early, events).await;
    }
}
