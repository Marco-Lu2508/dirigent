//! The Hermes driver: one driver per configured Hermes instance, a profile per session.
//!
//! Every session runs `hermes -p <profile> acp` as its own viewer process (the profile comes from
//! [`StartSession::profile`], `default` when none is given) and speaks ACP through `dirigent-acp`. Around the
//! conversation the driver adds what Hermes offers beyond ACP: resuming a Hermes session with `session/load`, steering
//! with `/steer`, sub-agents polled from the instance's gateway, and a warm spare viewer that hides most of Hermes'
//! start-up time. Memory, skills and cron jobs are reached through Hermes' own API only, never through its files.

mod actor;
mod admin;
mod spare;
mod subagents;

use std::io::ErrorKind;
use std::sync::Arc;

use dirigent_acp::{AcpError, AcpSession, AcpSessionConfig, AgentCommand};
use dirigent_hermes::{ProfileInfo, hermes_command, scan_profiles, viewer_command};
use dirigent_types::{AgentId, AgentInfo, AgentProfile, AgentProtocol};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

pub use dirigent_hermes::{HermesInstance, HermesInstanceConfig, ProfileFilter, SshTarget, Transport};

use self::actor::{Actor, Start};
use self::spare::{SpareKey, Spares};
use crate::ask::AskSettings;
use crate::{AgentDriver, AgentRequest, AgentResponse, DriverError, SessionHandle, StartSession};

/// Capacity of the command channel into a session.
const COMMAND_BUFFER: usize = 32;
/// Capacity of the event channel out of a session.
const EVENT_BUFFER: usize = 1024;
/// The profile used when a session names none.
const DEFAULT_PROFILE: &str = "default";

/// Runs the sessions of one Hermes instance; each session names its profile.
pub struct HermesDriver {
    info: AgentInfo,
    instance: Arc<HermesInstance>,
    spares: Spares,
    ask: AskSettings,
}

impl std::fmt::Debug for HermesDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HermesDriver").field("id", &self.info.id).finish_non_exhaustive()
    }
}

impl HermesDriver {
    /// A driver for `instance`, listed as available or not. The id is the instance's configured id. Starts no
    /// process.
    #[must_use]
    pub fn new(instance: Arc<HermesInstance>, available: bool) -> Self {
        let cfg = instance.config();
        let info = AgentInfo {
            id: AgentId::new(cfg.id.clone()),
            name: "Hermes".to_owned(),
            protocol: AgentProtocol::Hermes,
            available,
            description: Some("Hermes Agent; choose a profile per session.".to_owned()),
            runtime: None,
        };
        let spares = Spares::new(cfg.warm_spare);
        Self { info, instance, spares, ask: AskSettings::default() }
    }

    /// The same driver with other question-dialog settings (clock, policy, timeout) for its sessions.
    #[must_use]
    pub fn with_ask(mut self, ask: AskSettings) -> Self {
        self.ask = ask;
        self
    }

    /// Like [`HermesDriver::new`], with `available` decided by running `hermes --version` on the instance's transport.
    pub async fn probe(instance: Arc<HermesInstance>) -> Self {
        let available = version_works(&instance).await;
        Self::new(instance, available)
    }

    /// The viewer command of a session and the key of its warm spare.
    fn viewer(&self, profile: &str, params: &StartSession) -> (AgentCommand, SpareKey) {
        let mut command = viewer_command(self.instance.config(), profile);
        command.env.extend(params.env.iter().cloned());
        let key = SpareKey { profile: profile.to_owned(), cwd: params.cwd.clone(), env: params.env.clone() };
        (command, key)
    }

    async fn start(&self, params: StartSession) -> Result<SessionHandle, DriverError> {
        // The working directory is only checked here when Hermes runs here: over SSH or Docker it exists on the
        // remote side (or not), and Hermes reports it itself.
        let local = self.instance.config().transport == Transport::Local;
        if local && !tokio::fs::metadata(&params.cwd).await.is_ok_and(|meta| meta.is_dir()) {
            return Err(DriverError::Spawn(format!(
                "working directory does not exist: {}",
                params.cwd.display()
            )));
        }
        let profile = self.profile_of(params.profile.as_deref())?;
        let (command, key) = self.viewer(&profile, &params);
        let config = AcpSessionConfig::new(command, params.cwd.clone()).with_remote_cwd(!local);
        let program = self.instance.config().program.clone();

        let ((session, agent_events), start) = match &params.resume {
            Some(binding) => {
                let load = config.clone().with_load_session(binding.agent_session_id.clone());
                match AcpSession::start(load).await {
                    Ok(started) => (started, Start::Restored),
                    Err(error @ (AcpError::Spawn(_) | AcpError::AuthRequired(_))) => {
                        return Err(start_error(&program, error));
                    }
                    Err(error) => {
                        tracing::debug!(%error, "Hermes could not load the session, starting a fresh one");
                        let started =
                            AcpSession::start(config.clone()).await.map_err(|e| start_error(&program, e))?;
                        (started, Start::RestoreFailed)
                    }
                }
            }
            None => match self.spares.take(&key).await {
                Some(started) => (started, Start::Fresh),
                None => (
                    AcpSession::start(config.clone()).await.map_err(|e| start_error(&program, e))?,
                    Start::Fresh,
                ),
            },
        };
        self.spares.refill(key, config);

        let mut capabilities = session.capabilities();
        capabilities.steer = true;
        capabilities.subagents = true;
        let agent_session_id = Some(session.agent_session_id().to_owned());
        let (command_tx, commands) = mpsc::channel(COMMAND_BUFFER);
        let (event_tx, events) = mpsc::channel(EVENT_BUFFER);
        let actor =
            Actor::new(session, agent_events, commands, event_tx, self.instance.clone(), self.ask.clone());
        tokio::spawn(actor.run(start));
        Ok(SessionHandle { capabilities, agent_session_id, commands: command_tx, events })
    }

    /// The profile of a session: `default` when none is named; a name must be safe as a command argument and allowed
    /// by the instance's profile filter.
    fn profile_of(&self, requested: Option<&str>) -> Result<String, DriverError> {
        let name = requested.unwrap_or(DEFAULT_PROFILE);
        let plain = !name.is_empty()
            && name.len() <= 64
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !name.starts_with(['-', '.']);
        if !plain {
            return Err(DriverError::Rejected(format!("`{name}` is not a valid Hermes profile name")));
        }
        let allowed = name == DEFAULT_PROFILE || self.instance.config().profiles.allows(name);
        if allowed {
            Ok(name.to_owned())
        } else {
            Err(DriverError::Rejected(format!("the profile `{name}` is not enabled")))
        }
    }

    /// The profiles of the instance: scanned from disk for a local one, `profiles.list` of the gateway otherwise.
    async fn profiles(&self) -> Result<Vec<AgentProfile>, DriverError> {
        if self.instance.config().transport == Transport::Local {
            let found = scan_profiles(self.instance.config())
                .await
                .map_err(|error| DriverError::Protocol(error.to_string()))?;
            return Ok(found.iter().map(profile_view).collect());
        }
        let client = self.instance.rpc().await.map_err(|error| DriverError::Protocol(error.to_string()))?;
        let listed: serde_json::Value = client
            .call("profiles.list", ())
            .await
            .map_err(|error| DriverError::Protocol(error.to_string()))?;
        let rows = listed.get("profiles").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
        let filter: &ProfileFilter = &self.instance.config().profiles;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let name = row.get("name")?.as_str()?.to_owned();
                let is_default = row.get("is_default").and_then(serde_json::Value::as_bool).unwrap_or(false);
                (is_default || filter.allows(&name)).then_some(AgentProfile {
                    name,
                    is_default,
                    description: None,
                    model: None,
                })
            })
            .collect())
    }
}

impl AgentDriver for HermesDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(self.start(params))
    }

    fn agent_request(
        &self,
        profile: Option<String>,
        request: AgentRequest,
    ) -> BoxFuture<'_, Result<AgentResponse, DriverError>> {
        Box::pin(async move {
            match request {
                AgentRequest::Profiles => self.profiles().await.map(AgentResponse::Profiles),
                other => admin::serve(self, profile, other).await,
            }
        })
    }
}

fn profile_view(profile: &ProfileInfo) -> AgentProfile {
    AgentProfile {
        name: profile.name.clone(),
        is_default: profile.is_default,
        description: None,
        model: None,
    }
}

/// Whether `hermes --version` runs and succeeds on the instance's transport.
///
/// The probe runs with a cleared environment: the minimal base (`PATH`, `HOME`, `TMPDIR`, locale) plus
/// the command's own variables — never the server's `DIRIGENT_*` or provider secrets.
async fn version_works(instance: &HermesInstance) -> bool {
    let command = hermes_command(instance.config(), &["--version".to_owned()]);
    let mut process = tokio::process::Command::new(&command.program);
    process
        .args(&command.args)
        .env_clear()
        .envs(
            ["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE", "LANGUAGE"]
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    process.envs(command.env.iter().map(|(key, value)| (key, value)));
    matches!(tokio::time::timeout(std::time::Duration::from_secs(30), process.status()).await, Ok(Ok(status)) if status.success())
}

/// Maps a start failure: a missing executable is reported as such, everything else as a spawn failure.
fn start_error(program: &str, error: AcpError) -> DriverError {
    match error {
        AcpError::Spawn(io) if io.kind() == ErrorKind::NotFound => DriverError::NotFound(program.to_owned()),
        AcpError::AuthRequired(methods) => DriverError::AuthRequired { methods, provider: None },
        other => DriverError::Spawn(other.to_string()),
    }
}
