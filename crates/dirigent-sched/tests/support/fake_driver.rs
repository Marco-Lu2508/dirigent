//! In-process scripted agent driver for the runner tests. It answers each prompt from a fixed script and never calls a
//! model. Every `start_session` is counted, so a test can assert that a fire was not replayed.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentBinding, AgentCapabilities, AgentInfo, AgentProtocol, SessionEventKind, SessionState, StopReason,
};
use tokio::sync::mpsc;

/// The agent session id every fake session reports.
pub const SESSION_ID: &str = "fake-session";

/// What the fake agent does with a prompt.
#[derive(Debug, Clone)]
pub enum Script {
    /// The turn ends normally.
    Reply,
    /// The turn ends with this stop reason (`MaxTokens`, `Cancelled`, ...).
    End(StopReason),
    /// The agent reports a failure with this text.
    Fail(String),
    /// The turn never ends (the agent is stuck).
    Hang,
}

/// A scripted agent driver that counts how often a session was started.
pub struct FakeDriver {
    info: AgentInfo,
    script: Script,
    starts: AtomicUsize,
    closes: Arc<AtomicUsize>,
    cancels: Arc<AtomicUsize>,
}

impl FakeDriver {
    /// A driver that answers every prompt with `script`.
    pub fn new(script: Script) -> Arc<Self> {
        Self::named("fake-agent", script)
    }

    /// A driver with the given configured agent id, answering every prompt with `script`.
    pub fn named(id: &str, script: Script) -> Arc<Self> {
        let info = AgentInfo {
            id: dirigent_types::AgentId::new(id),
            name: "Fake agent".to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        };
        Arc::new(Self {
            info,
            script,
            starts: AtomicUsize::new(0),
            closes: Arc::new(AtomicUsize::new(0)),
            cancels: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// How many sessions were started so far.
    pub fn starts(&self) -> usize {
        self.starts.load(Ordering::SeqCst)
    }

    /// How many `Close` commands sessions received so far.
    pub fn closes(&self) -> usize {
        self.closes.load(Ordering::SeqCst)
    }

    /// How many `Cancel` commands sessions received so far.
    pub fn cancels(&self) -> usize {
        self.cancels.load(Ordering::SeqCst)
    }
}

impl AgentDriver for FakeDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(
        &self,
        _params: StartSession,
    ) -> Pin<Box<dyn Future<Output = Result<SessionHandle, DriverError>> + Send + '_>> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let script = self.script.clone();
        let closes = Arc::clone(&self.closes);
        let cancels = Arc::clone(&self.cancels);
        Box::pin(async move {
            let (commands, command_rx) = mpsc::channel(8);
            let (event_tx, events) = mpsc::channel(32);
            tokio::spawn(serve(script, command_rx, event_tx, closes, cancels));
            Ok(SessionHandle {
                capabilities: AgentCapabilities::default(),
                agent_session_id: Some(SESSION_ID.to_owned()),
                commands,
                events,
            })
        })
    }
}

/// The session actor: announces itself, then answers each prompt according to the script.
async fn serve(
    script: Script,
    mut commands: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    closes: Arc<AtomicUsize>,
    cancels: Arc<AtomicUsize>,
) {
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    let _ = events.send(SessionEventKind::AgentBound(AgentBinding::new(SESSION_ID))).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    while let Some(command) = commands.recv().await {
        match command {
            SessionCommand::Prompt { accepted, .. } => {
                let _ = accepted.send(Ok(()));
                let _ = events.send(SessionEventKind::StateChanged(SessionState::Running)).await;
                match &script {
                    Script::Reply => {
                        let _ = events
                            .send(SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn })
                            .await;
                        let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
                    }
                    Script::End(reason) => {
                        let _ =
                            events.send(SessionEventKind::TurnEnded { stop_reason: reason.clone() }).await;
                        let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
                    }
                    Script::Fail(reason) => {
                        let state = SessionState::Failed { reason: reason.clone() };
                        let _ = events.send(SessionEventKind::StateChanged(state)).await;
                    }
                    Script::Hang => {}
                }
            }
            SessionCommand::Cancel { reply } => {
                cancels.fetch_add(1, Ordering::SeqCst);
                let _ = reply.send(Ok(()));
            }
            SessionCommand::Close => {
                closes.fetch_add(1, Ordering::SeqCst);
                let _ = events.send(SessionEventKind::Closed).await;
                break;
            }
            _ => {}
        }
    }
}
