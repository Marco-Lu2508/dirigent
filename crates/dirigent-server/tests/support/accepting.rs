//! A scripted agent that offers session controls and accepts every `SetControl`, whatever the value.
//!
//! The driver layer (`dirigent-acp` `controls::validate`) refuses a value outside the offered choices. This mock does
//! not, so a test of the server's own checks passes or fails on the server alone: a missing server check shows up as
//! a `SetControl` the test finds in [`Sets`].

use std::sync::{Arc, Mutex, PoisonError};

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, ControlOption, ControlValue, SessionControls,
    SessionEventKind, SessionState,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

/// The `SetControl` commands the driver received, oldest first: the control id and the value.
pub type Sets = Arc<Mutex<Vec<(String, ControlValue)>>>;

/// A copy of what the driver received so far.
#[must_use]
pub fn received(sets: &Sets) -> Vec<(String, ControlValue)> {
    sets.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// A driver that offers fixed controls in every session and accepts every value it is asked to set.
#[derive(Debug)]
pub struct AcceptingDriver {
    info: AgentInfo,
    options: Vec<ControlOption>,
    sets: Sets,
}

impl AcceptingDriver {
    /// A driver with the id `id` whose sessions report `options` as their controls.
    #[must_use]
    pub fn new(id: &str, options: Vec<ControlOption>) -> Self {
        let info = AgentInfo {
            id: AgentId::new(id),
            name: format!("Accepting {id}"),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        };
        Self { info, options, sets: Arc::new(Mutex::new(Vec::new())) }
    }

    /// The record of the `SetControl` commands. Take it before [`AcceptingDriver::arc`].
    #[must_use]
    pub fn sets(&self) -> Sets {
        Arc::clone(&self.sets)
    }

    /// The driver as the trait object the server takes.
    #[must_use]
    pub fn arc(self) -> Arc<dyn AgentDriver> {
        Arc::new(self)
    }
}

impl AgentDriver for AcceptingDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        let controls = SessionControls { options: self.options.clone() };
        let sets = Arc::clone(&self.sets);
        Box::pin(async move {
            let (cmd_tx, cmd_rx) = mpsc::channel(32);
            let (evt_tx, evt_rx) = mpsc::channel(256);
            tokio::spawn(run_actor(cmd_rx, evt_tx, controls, sets));
            Ok(SessionHandle {
                capabilities: AgentCapabilities::default(),
                agent_session_id: None,
                commands: cmd_tx,
                events: evt_rx,
            })
        })
    }
}

/// One session's actor: it reports its controls before `Idle`, then accepts every `SetControl`.
async fn run_actor(
    mut cmds: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    mut controls: SessionControls,
    sets: Sets,
) {
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    let _ = events.send(SessionEventKind::ControlsChanged(controls.clone())).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            SessionCommand::SetControl { control_id, value, reply } => {
                sets.lock().unwrap_or_else(PoisonError::into_inner).push((control_id.clone(), value.clone()));
                if let Some(option) = controls.options.iter_mut().find(|o| o.id == control_id) {
                    option.value = value;
                }
                let _ = reply.send(Ok(()));
                let _ = events.send(SessionEventKind::ControlsChanged(controls.clone())).await;
            }
            SessionCommand::Close => {
                let _ = events.send(SessionEventKind::StateChanged(SessionState::Closed)).await;
                let _ = events.send(SessionEventKind::Closed).await;
                break;
            }
            other => {
                let what = other.name();
                other.refuse(DriverError::Unsupported(what.to_owned()));
            }
        }
    }
}
