//! Configuration for starting an agent session.

use std::path::PathBuf;
use std::time::Duration;

/// How to start the agent process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentCommand {
    /// Executable to run.
    pub program: String,
    /// Arguments, passed unchanged.
    pub args: Vec<String>,
    /// Environment variables added to the inherited environment.
    pub env: Vec<(String, String)>,
    /// Inherited variables whose names start with one of these prefixes are removed before `env` is applied.
    pub env_remove_prefixes: Vec<String>,
}

/// How long the handshake (`initialize` and `session/new` or `session/load`) may take by default.
pub const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(90);

/// What a session needs to start: the agent command and the directory it works in.
///
/// Build it with [`AcpSessionConfig::new`] and the `with_*` methods, so that fields added later do not break callers.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AcpSessionConfig {
    /// The agent process to start.
    pub command: AgentCommand,
    /// Working directory of the agent process. File access of the agent is confined to it.
    pub cwd: PathBuf,
    /// How long the handshake may take before the start fails with [`crate::AcpError::Initialize`] and the agent is
    /// killed. Default 90 seconds.
    pub handshake_timeout: Duration,
    /// When set, the handshake sends `session/load` for this agent session id instead of `session/new`. The updates
    /// the agent replays before it answers arrive as ordinary events and form the initial transcript.
    pub load_session: Option<String>,
    /// When set, the handshake restores this agent session with `session/resume`, else `session/load` with the
    /// replay discarded, else `session/new`. Set by [`crate::AcpSession::start_resuming`].
    pub resume_session: Option<String>,
    /// The agent runs on another machine or in a container (the command is `ssh` or `docker exec`), so `cwd` is a
    /// path over there: it is not canonicalised here and the command is spawned in this process's own directory.
    pub remote_cwd: bool,
    /// Frame observer on the ACP streams: every frame is reported to it in order. Test seam only.
    #[cfg(feature = "test-seams")]
    pub frame_observer: Option<crate::tap::Observer>,
}

impl AcpSessionConfig {
    /// A configuration with the defaults: a 90 second handshake timeout and a new session.
    #[must_use]
    pub fn new(command: AgentCommand, cwd: impl Into<PathBuf>) -> Self {
        Self {
            command,
            cwd: cwd.into(),
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            load_session: None,
            resume_session: None,
            remote_cwd: false,
            #[cfg(feature = "test-seams")]
            frame_observer: None,
        }
    }

    /// Reports every ACP frame to `observer`, in order (test seam, `test-seams` feature only).
    #[cfg(feature = "test-seams")]
    #[must_use]
    pub fn with_frame_observer(mut self, observer: crate::tap::Observer) -> Self {
        self.frame_observer = Some(observer);
        self
    }

    /// Marks `cwd` as a path on the machine or container the command reaches, see [`AcpSessionConfig::remote_cwd`].
    #[must_use]
    pub fn with_remote_cwd(mut self, remote: bool) -> Self {
        self.remote_cwd = remote;
        self
    }

    /// Sets the handshake timeout.
    #[must_use]
    pub fn with_handshake_timeout(mut self, timeout: Duration) -> Self {
        self.handshake_timeout = timeout;
        self
    }

    /// Loads the agent session `id` with `session/load` instead of creating a new one.
    #[must_use]
    pub fn with_load_session(mut self, id: impl Into<String>) -> Self {
        self.load_session = Some(id.into());
        self
    }
}
