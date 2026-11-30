//! Where a Prime daemon lives and how to start it: socket resolution, detached spawn and the connect loop.

use std::ffi::OsString;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use tokio::net::UnixStream;

use crate::client::ClientError;

/// Environment variable that overrides the daemon socket, as in Prime.
const SOCKET_ENV: &str = "PRIME_AGENT_DAEMON_SOCKET";
/// Variables of Dirigent's own environment that a spawned daemon inherits.
const FORWARDED_ENV: [&str; 4] = ["PATH", "HOME", "LANG", "TMPDIR"];
/// Interval between connect attempts while a freshly spawned daemon comes up.
const SPAWN_POLL: Duration = Duration::from_millis(25);

/// Whether the client may start the daemon when none answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpawnPolicy {
    /// Never start a daemon; an absent daemon is an error.
    #[default]
    Never,
    /// Start the daemon detached when nothing listens on the socket.
    IfAbsent,
}

/// One Prime daemon: its socket and how to start it.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// Unix socket of the supervisor.
    pub socket: PathBuf,
    /// Daemon executable, started as `<binary> --mode daemon --daemon-socket <socket>`.
    pub binary: PathBuf,
    /// Value for `PRIME_AGENT_CODING_AGENT_DIR` of a spawned daemon.
    pub agent_dir: Option<PathBuf>,
    /// Whether a missing daemon is started.
    pub spawn: SpawnPolicy,
    /// Extra environment for a spawned daemon. `DIRIGENT_*` and `PRIME_AGENT_INTERNAL_*` entries are dropped.
    pub env: Vec<(String, String)>,
    /// File that receives the spawned daemon's stderr (appended). `None` discards it.
    pub log_file: Option<PathBuf>,
}

impl Endpoint {
    /// An endpoint at `socket` that never spawns.
    #[must_use]
    pub fn new(socket: PathBuf, binary: PathBuf) -> Self {
        Self { socket, binary, agent_dir: None, spawn: SpawnPolicy::Never, env: Vec::new(), log_file: None }
    }

    /// Prime's own socket choice: `PRIME_AGENT_DAEMON_SOCKET`, else `${TMPDIR:-/tmp}/prime-agent-<euid>/daemon.sock`.
    #[must_use]
    pub fn default_socket() -> PathBuf {
        resolve_socket(
            std::env::var_os(SOCKET_ENV),
            std::env::var_os("TMPDIR"),
            rustix::process::geteuid().as_raw(),
        )
    }

    /// Connects to the socket, starting the daemon first when allowed and needed. Returns the stream and whether
    /// this call started the daemon.
    pub(crate) async fn open(
        &self,
        may_spawn: bool,
        spawn_timeout: Duration,
    ) -> Result<(UnixStream, bool), ClientError> {
        let first = match UnixStream::connect(&self.socket).await {
            Ok(stream) => return Ok((stream, false)),
            Err(error) => error,
        };
        if let Ok(meta) = tokio::fs::metadata(&self.socket).await
            && !meta.file_type().is_socket()
        {
            return Err(ClientError::Unreachable(format!(
                "{} exists and is not a socket",
                self.socket.display()
            )));
        }
        let absent =
            matches!(first.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused);
        if !absent {
            return Err(ClientError::Unreachable(format!("{}: {first}", self.socket.display())));
        }
        if !(may_spawn && self.spawn == SpawnPolicy::IfAbsent) {
            return Err(ClientError::Unreachable(format!("no daemon at {}: {first}", self.socket.display())));
        }
        self.spawn_daemon()?;
        let deadline = tokio::time::Instant::now() + spawn_timeout;
        loop {
            match UnixStream::connect(&self.socket).await {
                Ok(stream) => return Ok((stream, true)),
                Err(error) if tokio::time::Instant::now() >= deadline => {
                    return Err(ClientError::Unreachable(format!(
                        "daemon started but {} did not answer within {spawn_timeout:?}: {error}",
                        self.socket.display()
                    )));
                }
                Err(_) => tokio::time::sleep(SPAWN_POLL).await,
            }
        }
    }

    /// Starts the daemon detached in its own process group. The child is never killed by Dirigent.
    fn spawn_daemon(&self) -> Result<(), ClientError> {
        let mut command = Command::new(&self.binary);
        command
            .arg("--mode")
            .arg("daemon")
            .arg("--daemon-socket")
            .arg(&self.socket)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0);
        for key in FORWARDED_ENV {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        if let Some(dir) = &self.agent_dir {
            command.env("PRIME_AGENT_CODING_AGENT_DIR", dir);
        }
        for (key, value) in self.env.iter().filter(|(key, _)| env_allowed(key)) {
            command.env(key, value);
        }
        command.stderr(self.stderr_target());
        match command.spawn() {
            Ok(mut child) => {
                // Reap the child when it ends; the daemon itself outlives this process.
                let _ = std::thread::Builder::new().name("prime-daemon-reaper".into()).spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(ClientError::NotInstalled(self.binary.clone()))
            }
            Err(error) => {
                Err(ClientError::Unreachable(format!("cannot start {}: {error}", self.binary.display())))
            }
        }
    }

    fn stderr_target(&self) -> Stdio {
        let Some(path) = &self.log_file else {
            return Stdio::null();
        };
        match std::fs::OpenOptions::new().create(true).append(true).open(path) {
            Ok(file) => Stdio::from(file),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "cannot open the Prime daemon log; discarding stderr");
                Stdio::null()
            }
        }
    }
}

/// Resolves the socket path from already-read inputs: explicit value, then `tmpdir`, then `/tmp`. Empty values count
/// as unset.
#[must_use]
pub fn resolve_socket(explicit: Option<OsString>, tmpdir: Option<OsString>, euid: u32) -> PathBuf {
    if let Some(path) = explicit.filter(|v| !v.is_empty()) {
        return PathBuf::from(path);
    }
    let base = tmpdir.filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    base.join(format!("prime-agent-{euid}")).join("daemon.sock")
}

/// Whether an extra environment entry may reach the daemon.
fn env_allowed(key: &str) -> bool {
    !(key.starts_with("DIRIGENT_") || key.starts_with("PRIME_AGENT_INTERNAL_"))
}
