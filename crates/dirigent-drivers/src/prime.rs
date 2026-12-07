//! The Prime driver: runs Prime Agent sessions through the Prime daemon's own socket protocol (P1-PRT6).
//!
//! One [`PrimeDriver`] per configured Prime daemon. It connects lazily, on the first session or request, and every
//! session shares that one connection ([`dirigent_prime::PrimeClient`]). Each Dirigent session is an actor that
//! subscribes to its Prime session's frames *before* it attaches, maps them with [`dirigent_prime::map`], and
//! re-attaches with a resume cursor after any gap (lost connection, new daemon generation, worker rebinding,
//! overflow). Prime has no event replay, so a re-attach catches up from the daemon's snapshot. The driver never
//! stops the daemon: sessions outlive Dirigent and are resumed through the binding it reports as `AgentBound`.

mod actor;
mod admin;
mod attach;
mod commands;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dirigent_prime::wire::command::CreateCommand;
use dirigent_prime::wire::{Command, Hello};
use dirigent_prime::{ClientError, Endpoint, PrimeClient};
use dirigent_types::{
    AgentCapabilities, AgentEvent, AgentFeature, AgentInfo, NoticeLevel, SessionEventKind, SessionState,
    TranscriptItem,
};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, mpsc, watch};

use self::actor::Actor;
pub use self::admin::goal_text;
use self::attach::Opening;
use crate::{AgentDriver, AgentRequest, AgentResponse, DriverError, SessionHandle, StartSession};

/// Capacity of the command channel into a session.
const COMMAND_BUFFER: usize = 32;
/// Capacity of the event channel out of a session.
const EVENT_BUFFER: usize = 1024;
/// Capacity of the daemon-wide event broadcast.
const AGENT_EVENT_BUFFER: usize = 256;
/// Environment prefixes that never reach a Prime worker.
const BLOCKED_ENV: [&str; 2] = ["DIRIGENT_", "PRIME_AGENT_INTERNAL_"];

/// Configuration of one Prime daemon entry.
#[derive(Debug, Clone)]
pub struct PrimeAgentConfig {
    /// The agent as shown in the UI.
    pub info: AgentInfo,
    /// Where the daemon listens and how to start it when absent. Its `env` is also the agent entry's environment
    /// that every session's worker gets (`launchEnv`).
    pub endpoint: Endpoint,
    /// Ask the workers not to send telemetry (`DO_NOT_TRACK=1`, `PRIME_AGENT_TELEMETRY=0` in `launchEnv`).
    pub telemetry_off: bool,
    /// How long a session waits for the daemon to come back after a lost connection before it fails.
    pub reconnect_deadline: Duration,
    /// Prime's scripted-engine seam, passed as `create.config.script`. Test builds only.
    #[cfg(feature = "test-seams")]
    pub test_script: Option<PathBuf>,
}

impl PrimeAgentConfig {
    /// A configuration with telemetry inherited and a 60 s reconnect deadline.
    #[must_use]
    pub fn new(info: AgentInfo, endpoint: Endpoint) -> Self {
        Self {
            info,
            endpoint,
            telemetry_off: false,
            reconnect_deadline: Duration::from_secs(60),
            #[cfg(feature = "test-seams")]
            test_script: None,
        }
    }
}

/// Runs the sessions of one Prime daemon over one shared connection.
pub struct PrimeDriver {
    core: Arc<Core>,
}

impl std::fmt::Debug for PrimeDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrimeDriver").field("id", &self.core.config.info.id).finish_non_exhaustive()
    }
}

/// State shared by the driver, its session actors and the daemon-wide forwarder.
pub(crate) struct Core {
    pub(crate) config: PrimeAgentConfig,
    client: Mutex<Option<PrimeClient>>,
    pub(crate) agent_events: broadcast::Sender<AgentEvent>,
    /// Dropped with the driver; the forwarder ends when it is gone.
    alive: watch::Sender<()>,
}

impl PrimeDriver {
    /// A driver for the daemon described by `config`. Connects nothing until it is used.
    #[must_use]
    pub fn new(config: PrimeAgentConfig) -> Self {
        let (agent_events, _) = broadcast::channel(AGENT_EVENT_BUFFER);
        let (alive, _) = watch::channel(());
        Self { core: Arc::new(Core { config, client: Mutex::new(None), agent_events, alive }) }
    }
}

impl Core {
    /// The shared client, connecting (and starting the daemon, when allowed) on first use.
    pub(crate) async fn client(self: &Arc<Self>) -> Result<PrimeClient, DriverError> {
        let mut slot = self.client.lock().await;
        if let Some(client) = slot.as_ref() {
            return Ok(client.clone());
        }
        let client_id = format!("dirigent-{}", uuid::Uuid::new_v4().simple());
        let client =
            PrimeClient::connect(self.config.endpoint.clone(), client_id).await.map_err(connect_error)?;
        let hello = client.hello();
        if let Some(warning) = hello.compat_warning() {
            tracing::warn!(version = ?hello.app_version, schema = ?hello.schema_id, "{warning}");
        }
        admin::spawn_forwarder(Arc::clone(self), client.clone(), self.alive.subscribe());
        *slot = Some(client.clone());
        Ok(client)
    }
}

impl AgentDriver for PrimeDriver {
    fn info(&self) -> &AgentInfo {
        &self.core.config.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(start(Arc::clone(&self.core), params))
    }

    fn agent_events(&self) -> Option<broadcast::Receiver<AgentEvent>> {
        let events = self.core.agent_events.subscribe();
        // Connect in the background, so the roster flows without waiting for the first session.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let core = Arc::clone(&self.core);
            runtime.spawn(async move {
                if let Err(error) = core.client().await {
                    tracing::debug!(%error, "Prime daemon not reachable yet");
                }
            });
        }
        Some(events)
    }

    fn agent_request(
        &self,
        _profile: Option<String>,
        request: AgentRequest,
    ) -> BoxFuture<'_, Result<AgentResponse, DriverError>> {
        Box::pin(admin::request(Arc::clone(&self.core), request))
    }
}

/// Connects, creates the Prime session (or leaves resuming to the actor) and spawns the session actor.
async fn start(core: Arc<Core>, params: StartSession) -> Result<SessionHandle, DriverError> {
    if !tokio::fs::metadata(&params.cwd).await.is_ok_and(|meta| meta.is_dir()) {
        return Err(DriverError::Spawn(format!(
            "working directory does not exist: {}",
            params.cwd.display()
        )));
    }
    let client = core.client().await?;
    let hello = client.hello();
    let capabilities = capabilities(&hello);
    let (command_tx, commands) = mpsc::channel(COMMAND_BUFFER);
    let (event_tx, events) = mpsc::channel(EVENT_BUFFER);
    // The channel is empty and its receiver alive, so this send cannot fail.
    let _ = event_tx.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    let launch = Launch { cwd: params.cwd.clone(), env: launch_env(&core.config, &params.env) };
    let (opening, agent_session_id) = match params.resume {
        Some(binding) => {
            let id = binding.agent_session_id.clone();
            (Opening::Resume(binding), Some(id))
        }
        None => match create(&client, &core.config, &launch, None).await {
            Ok(created) => {
                let id = created.session_id.clone();
                (Opening::Created(created), Some(id))
            }
            Err(ClientError::Rejected { error, .. }) => {
                let reason = format!("Prime refused to create the session: {error}");
                let notice = TranscriptItem::Notice { level: NoticeLevel::Error, text: reason.clone() };
                let _ = event_tx.send(SessionEventKind::ItemAdded(notice)).await;
                let _ = event_tx.send(SessionEventKind::StateChanged(SessionState::Failed { reason })).await;
                return Ok(SessionHandle {
                    capabilities,
                    agent_session_id: None,
                    commands: command_tx,
                    events,
                });
            }
            Err(other) => return Err(commands::client_error(other, "sessions")),
        },
    };
    let actor = Actor::new(Arc::clone(&core), client, capabilities, launch, commands, event_tx);
    tokio::spawn(actor.run(opening));
    Ok(SessionHandle { capabilities, agent_session_id, commands: command_tx, events })
}

/// What a session's worker is started with.
#[derive(Debug, Clone)]
pub(crate) struct Launch {
    pub(crate) cwd: PathBuf,
    pub(crate) env: Vec<(String, String)>,
}

/// A Prime session that `create` started or reopened.
#[derive(Debug, Clone)]
pub(crate) struct Created {
    /// `activeSessionId`, the worker id that commands name.
    pub(crate) handle: String,
    /// `sessionId`, stable across workers.
    pub(crate) session_id: String,
    /// `sessionFile`.
    pub(crate) session_file: Option<String>,
}

/// Sends `create`: resident, unnamed, with the filtered launch environment; `session_path` reopens a saved file.
pub(crate) async fn create(
    client: &PrimeClient,
    config: &PrimeAgentConfig,
    launch: &Launch,
    session_path: Option<String>,
) -> Result<Created, ClientError> {
    #[allow(unused_mut, reason = "only test builds add the script seam")]
    let mut cfg = json!({ "cwd": launch.cwd.display().to_string() });
    #[cfg(feature = "test-seams")]
    if let Some(script) = &config.test_script {
        cfg["script"] = json!(script.display().to_string());
    }
    let _ = config;
    let command = CreateCommand {
        config: Some(cfg),
        session_path,
        name: None,
        lifecycle: Some("resident".to_owned()),
        launch_env: Some(launch.env.clone()),
    };
    let data = client.request(Command::Create(command)).await?;
    let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
    let handle = text("activeSessionId").or_else(|| text("id")).unwrap_or_default();
    Ok(Created {
        session_id: text("sessionId").unwrap_or_else(|| handle.clone()),
        handle,
        session_file: text("sessionFile"),
    })
}

/// The agent entry's environment plus the session's, without Dirigent's or Prime's internal variables.
fn launch_env(config: &PrimeAgentConfig, session: &[(String, String)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = config
        .endpoint
        .env
        .iter()
        .chain(session)
        .filter(|(key, _)| !BLOCKED_ENV.iter().any(|prefix| key.starts_with(prefix)))
        .cloned()
        .collect();
    if config.telemetry_off {
        env.push(("DO_NOT_TRACK".to_owned(), "1".to_owned()));
        env.push(("PRIME_AGENT_TELEMETRY".to_owned(), "0".to_owned()));
    }
    env
}

/// What every session of this daemon supports, from its `serverCapabilities`.
pub(crate) fn capabilities(hello: &Hello) -> AgentCapabilities {
    let has = |name: &str| hello.server_capabilities.iter().any(|c| c == name);
    AgentCapabilities {
        load_session: true,
        image_prompts: false,
        embedded_context: false,
        cancel: true,
        set_model: has("model_catalog"),
        steer: true,
        resume_session: true,
        reattach: true,
        compact: true,
        goals: true,
        autonomy: true,
        subagents: has("agent_roster"),
        heartbeats: has("heartbeat_management"),
        refinement: true,
        export: true,
    }
}

/// Agent-level features of this daemon, from its `serverCapabilities`.
pub(crate) fn features(hello: &Hello) -> Vec<AgentFeature> {
    let has = |name: &str| hello.server_capabilities.iter().any(|c| c == name);
    let mut out = vec![AgentFeature::SavedSessions];
    if has("agent_roster") {
        out.push(AgentFeature::Roster);
    }
    if has("heartbeat_catalog") || has("heartbeat_management") {
        out.push(AgentFeature::Schedules);
    }
    if has("factory_activity") {
        out.push(AgentFeature::Factory);
    }
    out
}

/// A connection failure as the driver error the server expects at start.
fn connect_error(error: ClientError) -> DriverError {
    match error {
        ClientError::NotInstalled(path) => DriverError::NotFound(path.display().to_string()),
        ClientError::Incompatible(text) => DriverError::Protocol(text),
        other => DriverError::Spawn(other.to_string()),
    }
}
