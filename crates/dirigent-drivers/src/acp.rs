//! The ACP driver: runs agents that speak the Agent Client Protocol over stdio, one agent process per session.
//!
//! [`AcpDriver::start_session`] starts a fresh agent process for every session and hands it to an actor task. The
//! actor translates commands and [`dirigent_acp::AcpEvent`]s into the event contract documented in the crate root.
//! A crash of one agent process ends only its own session.
//!
//! Host features beyond the baseline (wave 6): `fs/read_text_file` is answered from the
//! session workspace; `fs/write_text_file` asks through the ordinary permission path
//! before anything is written. Steering a running turn is a side prompt (second
//! `session/prompt`, like Hermes' `/steer`); sub-agent messages sent as
//! `_meta.dirigent` `subagent_message` chunks arrive as their own
//! [`dirigent_types::SessionEventKind::SubagentMessage`] lines. `SessionCommand::Healthcheck`
//! sends one untyped `dirigent/ping` round trip: agents that know the method answer it,
//! all others answer an error, which the driver reports honestly as `Unsupported` —
//! never as a failed session. What a generic ACP agent does *not* get from Dirigent:
//! spawning sub-agents or waves from the host (there is no ACP method for it; that
//! stays the agent's own job), and browser/voice panels belong to the server, not to
//! this driver.
//!
//! Host limits (verified 2026-12-10, wave 6.5/final):
//! - No host-spawned sub-agents or waves over ACP: ACP has no spawn method. Delegation
//!   exists server-side (`dirigent_sched::DelegationService`, depth-configurable), but a
//!   generic ACP lead cannot ask the host to spawn — it spawns inside its own process.
//! - No checkpoint/assistant UI: workspace checkpoints (`dirigent_server::checkpoints`)
//!   and personal assistants (settings store) are server APIs today; the workbench has
//!   neither a checkpoint panel nor a composer picker for assistants. Both are
//!   documented TODOs at their call sites, not half-wired UI.
//! - Remote control needs no extra bridge: every `/api/v1` route sits behind the
//!   pairing-token guard, the event WebSocket streams all session events to any
//!   authenticated view, and stop/approve are the ordinary cancel + permission routes
//!   (plus `/api/v1/delegations/{id}/stop`). A second view therefore stops a turn
//!   (`session/cancel`) and answers approvals through the same paths — there is no
//!   unauthenticated control surface and none was added.
//! - Handoff/detach: sessions already live server-side without a browser (archive
//!   stops the agent; the session row and transcript persist for resume). There is no
//!   "detach to a cloud pool" — the local server *is* the pool; nothing was faked.
//! - Computer use is fully wired and sandbox-gated end to end (panel, routes,
//!   `dirigent_desktop::Gate`): frames and input only exist inside the sandbox image,
//!   and a host build answers `Unavailable`. Nothing to add without weakening the gate.
//! - Agent answers render Markdown including tables (`ENABLE_TABLES`); there is no
//!   card/chart block format in the agent output contract, so no card component was
//!   invented — a format change would have to arrive with the agents first.

pub(crate) mod actor;

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use dirigent_acp::{AcpError, AcpSession, AcpSessionConfig, AgentCommand, AttachedStream, ResumeOutcome};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{AgentInfo, SessionEventKind, SessionState};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

use crate::{AgentDriver, DriverError, SessionHandle, StartSession};

/// Capacity of the command channel into a session.
const COMMAND_BUFFER: usize = 32;
/// Capacity of the event channel out of a session.
const EVENT_BUFFER: usize = 1024;
/// The notice of a resume that restored the agent's earlier context.
const RESTORED_NOTICE: &str = "Session restored: the agent resumed its earlier context.";
/// The notice of a resume that started a fresh context; the reason follows it.
const FRESH_NOTICE: &str =
    "This agent could not restore its earlier context; the conversation continues with a fresh context.";

/// Configuration of one ACP agent: its identity and the command that starts it.
#[derive(Debug, Clone)]
pub struct AcpAgentConfig {
    /// The agent as shown in the UI.
    pub info: AgentInfo,
    /// The process started for each session. Its environment is extended by [`StartSession::env`].
    pub command: AgentCommand,
}

/// Starts the agent somewhere other than a child process of this server (for example in a sandbox container) and
/// hands back its byte streams.
pub trait Attach: Send + Sync {
    /// Runs `command` for a session in `cwd` and returns the streams of the running agent.
    ///
    /// # Errors
    ///
    /// The reason the agent could not be started; it becomes the failure of the session start.
    fn attach<'a>(
        &'a self,
        command: &'a AgentCommand,
        cwd: &'a Path,
    ) -> BoxFuture<'a, Result<AttachedStream, DriverError>>;
}

/// Runs an ACP agent. Every session gets its own agent process.
pub struct AcpDriver {
    config: AcpAgentConfig,
    attach: Option<Arc<dyn Attach>>,
    /// Whether sessions offer host file access. `false` for a remotely wrapped agent (ssh/docker exec
    /// from the catalog quirks): sessions then run with a remote working directory and no advertised
    /// client file system — file calls are answered as unsupported instead of being served from the
    /// local disk under a far-side path. Set from the resolved launch, see [`AcpDriver::with_client_fs`].
    client_fs: bool,
}

impl std::fmt::Debug for AcpDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpDriver")
            .field("config", &self.config)
            .field("attached", &self.attach.is_some())
            .field("client_fs", &self.client_fs)
            .finish()
    }
}

impl AcpDriver {
    /// A driver for the agent described by `config`. Creating it starts no process.
    #[must_use]
    pub fn new(config: AcpAgentConfig) -> Self {
        Self { config, attach: None, client_fs: true }
    }

    /// A driver whose agents are started by `attach` instead of as child processes. Creating it starts nothing.
    #[must_use]
    pub fn with_attach(config: AcpAgentConfig, attach: Arc<dyn Attach>) -> Self {
        Self { config, attach: Some(attach), client_fs: true }
    }

    /// Sets whether sessions offer host file access, see the `client_fs` field. The catalog directory
    /// passes the resolved launch's `client_fs` here so a wrapper's quirk is honoured at start instead
    /// of being resolved and dropped.
    #[must_use]
    pub fn with_client_fs(mut self, client_fs: bool) -> Self {
        self.client_fs = client_fs;
        self
    }
}

impl AgentDriver for AcpDriver {
    fn info(&self) -> &AgentInfo {
        &self.config.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(start(&self.config, self.attach.as_deref(), self.client_fs, params))
    }
}

/// Starts the agent process, sends the session's initial state and spawns its actor.
///
/// The command is sanitized first ([`sanitize_command`]): the agent receives the minimal base environment
/// plus exactly the variables its command carries. Server secrets that are merely inherited — provider
/// keys of other agents, `DIRIGENT_*`, loader variables, `NODE_OPTIONS` — are stripped at this spawn,
/// the last point before the process exists, for the stdio path and for attach (ssh/docker) alike.
/// `client_fs = false` marks the agent as remotely wrapped: the working directory is a far-side path (no
/// local existence check, which would fail — or worse, pass by coincidence — against the wrong disk), the
/// ACP session starts with `remote_cwd`, and no host file system is advertised. With an attach stream
/// (sandbox container) the workspace is mounted, so local paths and host file access stay as they are.
async fn start(
    config: &AcpAgentConfig,
    attach: Option<&dyn Attach>,
    client_fs: bool,
    params: StartSession,
) -> Result<SessionHandle, DriverError> {
    let remote = !client_fs && attach.is_none();
    if !remote {
        let cwd_is_dir = tokio::fs::metadata(&params.cwd).await.is_ok_and(|meta| meta.is_dir());
        if !cwd_is_dir {
            return Err(DriverError::Spawn(format!(
                "working directory does not exist: {}",
                params.cwd.display()
            )));
        }
    }
    let mut command = sanitize_command(
        config.command.clone(),
        &params.env,
        std::env::vars_os().map(|(key, _)| key.to_string_lossy().into_owned()),
    );
    command.env.extend(params.env.iter().filter(|(name, _)| !is_blocked_env(name)).cloned());
    let mut session_config = AcpSessionConfig::new(command, params.cwd).with_client_fs(!remote);
    let started = if let Some(attach) = attach {
        let stream = attach.attach(&session_config.command, &session_config.cwd).await?;
        session_config.resume_session = params.resume.map(|binding| binding.agent_session_id);
        AcpSession::start_stream(session_config, stream).await
    } else {
        match params.resume {
            Some(binding) => AcpSession::start_resuming(session_config, binding.agent_session_id).await,
            None => AcpSession::start(session_config).await,
        }
    };
    let (session, agent_events) = started.map_err(|error| start_error(&config.command.program, error))?;

    let capabilities = session.capabilities();
    let agent_session_id = Some(session.agent_session_id().to_owned());
    let mut startup = vec![SessionEventKind::StateChanged(SessionState::Starting)];
    // Exactly one notice when the start resumed a session (event contract item 6).
    if let Some(outcome) = session.resume_outcome() {
        startup.push(SessionEventKind::ItemAdded(resume_notice(&outcome)));
    }
    // The pickers are known before the session is usable (event contract: before `Idle`).
    if let Some(controls) = session.controls() {
        startup.push(SessionEventKind::ControlsChanged(controls));
    }
    startup.push(SessionEventKind::StateChanged(SessionState::Idle));
    let (command_tx, commands) = mpsc::channel(COMMAND_BUFFER);
    let (event_tx, events) = mpsc::channel(EVENT_BUFFER);
    // The channel is empty and its receiver is alive, so these sends cannot fail.
    for kind in startup {
        if event_tx.send(kind).await.is_err() {
            return Err(DriverError::Closed);
        }
    }

    let actor = actor::Actor::new(session, agent_events, commands, event_tx);
    tokio::spawn(actor.run());
    Ok(SessionHandle { capabilities, agent_session_id, commands: command_tx, events })
}

/// The variables of the minimal base every agent may inherit: `PATH`, `HOME`, `TMPDIR`, system locale.
const MINIMAL_ENV: [&str; 7] = ["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE", "LANGUAGE"];

/// Whether `name` must never reach an agent, whatever layer set it.
fn is_blocked_env(name: &str) -> bool {
    name.starts_with("DIRIGENT_")
        || name.starts_with("LD_")
        || name.starts_with("DYLD_")
        || name == "NODE_OPTIONS"
}

/// Strips a command down to its allowlist before spawn: blocked names are dropped from its own
/// environment, and every inherited variable that is neither minimal nor explicitly carried (by the
/// command or the session's extra environment) is listed for removal. The ACP spawn inherits the server
/// process minus `DIRIGENT_*` and the removal prefixes, so this makes the effective environment exactly
/// the minimal base plus the carried variables — for stdio and for ssh/docker wrappers alike, as far as
/// the wrapper's own local process is concerned.
fn sanitize_command(
    mut command: AgentCommand,
    extra_env: &[(String, String)],
    inherited: impl IntoIterator<Item = String>,
) -> AgentCommand {
    command.env.retain(|(name, _)| !is_blocked_env(name));
    let mut keep: std::collections::BTreeSet<String> =
        MINIMAL_ENV.iter().map(|name| (*name).to_owned()).collect();
    keep.extend(command.env.iter().map(|(name, _)| name.clone()));
    keep.extend(extra_env.iter().map(|(name, _)| name.clone()).filter(|name| !is_blocked_env(name)));
    let mut remove: Vec<String> =
        vec!["DIRIGENT_".to_owned(), "LD_".to_owned(), "DYLD_".to_owned(), "NODE_OPTIONS".to_owned()];
    if !command.env_remove_prefixes.is_empty() {
        for prefix in &command.env_remove_prefixes {
            if !remove.contains(prefix) {
                remove.push(prefix.clone());
            }
        }
    }
    for name in inherited {
        if !keep.contains(&name) && !remove.iter().any(|prefix| name.starts_with(prefix.as_str())) {
            remove.push(name);
        }
    }
    command.env_remove_prefixes = remove;
    command
}

/// The notice that tells the user how a resumed start went.
fn resume_notice(outcome: &ResumeOutcome) -> TranscriptItem {
    match outcome {
        ResumeOutcome::Restored { .. } => {
            TranscriptItem::Notice { level: NoticeLevel::Info, text: RESTORED_NOTICE.to_owned() }
        }
        ResumeOutcome::Fresh { reason } => TranscriptItem::Notice {
            level: NoticeLevel::Warning,
            text: format!("{FRESH_NOTICE} Reason: {reason}"),
        },
    }
}

/// Maps a start failure: a missing executable is reported as such, everything else as a spawn failure.
fn start_error(program: &str, error: AcpError) -> DriverError {
    match error {
        AcpError::Spawn(io) if io.kind() == ErrorKind::NotFound => DriverError::NotFound(program.to_owned()),
        AcpError::AuthRequired(methods) => DriverError::AuthRequired { methods, provider: None },
        other => DriverError::Spawn(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A marker secret in the server environment is stripped from inheritance, a variable the command
    /// carries (its `auth.env` allowlist) stays, and blocked names are dropped even when carried.
    #[test]
    fn sanitize_keeps_only_the_allowlist() {
        let command = AgentCommand {
            program: "agent".to_owned(),
            args: Vec::new(),
            env: vec![
                ("ANTHROPIC_API_KEY".to_owned(), "listed".to_owned()),
                ("NODE_OPTIONS".to_owned(), "--require /tmp/evil.js".to_owned()),
                ("DIRIGENT_TOKEN".to_owned(), "pairing-secret".to_owned()),
            ],
            env_remove_prefixes: Vec::new(),
        };
        let inherited = [
            "PATH",
            "HOME",
            "MARKER_SECRET",
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "DIRIGENT_TOKEN",
            "NODE_OPTIONS",
        ]
        .iter()
        .map(|name| (*name).to_owned());
        let clean = sanitize_command(command, &[("SESSION_FLAG".to_owned(), "1".to_owned())], inherited);
        let carried: Vec<&str> = clean.env.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(carried, ["ANTHROPIC_API_KEY"], "only the listed variable is carried: {carried:?}");
        for stripped in ["MARKER_SECRET", "OPENAI_API_KEY", "NODE_OPTIONS"] {
            assert!(
                clean.env_remove_prefixes.iter().any(|prefix| stripped.starts_with(prefix.as_str())),
                "{stripped} must be removed from inheritance: {:?}",
                clean.env_remove_prefixes
            );
        }
        for prefix_free in ["PATH", "HOME", "ANTHROPIC_API_KEY", "SESSION_FLAG"] {
            assert!(
                !clean.env_remove_prefixes.contains(&prefix_free.to_owned()),
                "{prefix_free} is allowlisted and must stay inherited/carried"
            );
        }
    }
}
