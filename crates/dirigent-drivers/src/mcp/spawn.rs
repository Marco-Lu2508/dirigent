//! Starting a stdio MCP server. This is the only place a secret value exists: it is resolved here, handed to the child's
//! environment and dropped (wiped) when the call returns. It is never logged and never part of an error.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use dirigent_types::{McpServer, McpTransport, valid_env_key};
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::process::{Child, Command};

use super::{McpError, SecretResolver};
use crate::capabilities::{check_unprivileged, child_env, resolve_program};

/// How long stopping a server may take before giving up on reaping it.
const REAP_WAIT: Duration = Duration::from_secs(5);

/// What a spawn needs besides the server entry.
#[derive(Debug, Clone, Default)]
pub struct SpawnOptions {
    /// The environment the allow-list is applied to (normally the process's own).
    pub parent_env: Vec<(OsString, OsString)>,
    /// Working directory when the entry names none.
    pub default_cwd: PathBuf,
    /// Allow running as a privileged user (the operator's decision).
    pub allow_privileged: bool,
}

/// A running MCP server. Dropping it kills the child; [`McpProcess::stop`] kills the whole process group and reaps it.
#[derive(Debug)]
pub struct McpProcess {
    /// The child, with piped standard input and output.
    pub child: Child,
}

impl McpProcess {
    /// Kills the process group of the server and waits for the child.
    pub async fn stop(mut self) {
        let group = self.child.id().and_then(|pid| i32::try_from(pid).ok()).and_then(Pid::from_raw);
        if let Some(group) = group {
            let _ = kill_process_group(group, Signal::KILL);
        }
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(REAP_WAIT, self.child.wait()).await;
    }
}

/// Starts the stdio server `server`. The child gets the allow-listed environment of `options.parent_env` and one
/// variable per `env_refs` entry, each value resolved through `resolver` right now.
///
/// # Errors
///
/// [`McpError::Secret`] naming the variable whose reference did not resolve, [`McpError::Invalid`] for an http
/// server or a bad name, [`McpError::Spawn`] when the process cannot start. No error contains a secret value.
pub async fn spawn(
    server: &McpServer,
    resolver: &dyn SecretResolver,
    options: &SpawnOptions,
) -> Result<McpProcess, McpError> {
    let McpTransport::Stdio { command, args, cwd } = &server.transport else {
        return Err(McpError::Invalid("an http server is not started as a process".to_owned()));
    };
    check_unprivileged(rustix::process::geteuid().is_root(), options.allow_privileged)
        .map_err(|_| McpError::Refused("refusing to run an MCP server as a privileged user"))?;
    let program = resolve_program(command, None)
        .map_err(|_| McpError::Spawn("the command is not an executable file".to_owned()))?;
    let mut process = Command::new(program);
    process
        .args(args)
        .current_dir(cwd.as_deref().map_or(options.default_cwd.as_path(), std::path::Path::new))
        .env_clear()
        .envs(child_env(options.parent_env.iter().cloned(), &[]))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    for (key, reference) in &server.env_refs {
        if !valid_env_key(key) || key.starts_with("DIRIGENT_") {
            return Err(McpError::Invalid(format!("environment variable {key} is not allowed")));
        }
        let value = resolver
            .resolve(reference)
            .map_err(|_| McpError::Secret(format!("the secret for {key} could not be resolved")))?;
        if value.expose().contains(&0) {
            return Err(McpError::Secret(format!("the secret for {key} contains a NUL byte")));
        }
        process.env(key, OsStr::from_bytes(value.expose()));
    }
    // A script written a moment ago can hit ETXTBSY; retry a few times.
    let mut attempt = 0;
    loop {
        match process.spawn() {
            Ok(child) => return Ok(McpProcess { child }),
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 5 => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(e) => return Err(McpError::Spawn(e.kind().to_string())),
        }
    }
}
