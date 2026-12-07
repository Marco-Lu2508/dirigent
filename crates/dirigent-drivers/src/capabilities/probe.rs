//! `CapabilityProbe`: runs an agent's own listing command under the driver process rules.
//!
//! The child gets an allow-listed environment (see [`child_env`]), no stdin, its own process group and a deadline.
//! A timeout or an output over the cap kills the WHOLE group and reaps the child before the error is returned, so
//! no process and no zombie is left behind. Only the agent's configured executable runs: [`CapabilityProbe::run_program`]
//! refuses any other path.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use dirigent_hermes::{HermesInstanceConfig, Transport};
use dirigent_types::Capability;
use futures::future::BoxFuture;
use tokio::process::Command;

use super::guard::{authorize, check_unprivileged, child_env, resolve_program};
use super::run::run_command;
use super::{CapabilityError, InventorySource, parse_hermes, parse_pi, valid_name};

/// The listing command may run this long.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// The listing command may print this many bytes on stdout.
pub const DEFAULT_MAX_STDOUT: usize = 1024 * 1024;
/// Which agent CLI is probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// `hermes skills list`.
    Hermes,
    /// `pi list`.
    Pi,
}

/// Runs one agent's listing command. Cheap to build; every call starts a fresh process.
#[derive(Debug, Clone)]
pub struct CapabilityProbe {
    agent: String,
    flavor: Flavor,
    configured: String,
    args: Vec<String>,
    extra_env: Vec<(String, String)>,
    parent_env: Vec<(OsString, OsString)>,
    cwd: PathBuf,
    timeout: Duration,
    max_stdout: usize,
    allow_privileged: bool,
    unsupported: Option<String>,
}

impl CapabilityProbe {
    /// A probe for the agent `agent` whose configured command is `program` (an absolute path or a bare name looked
    /// up on `PATH`). The parent environment is read from the process now.
    #[must_use]
    pub fn new(agent: impl Into<String>, flavor: Flavor, program: impl Into<String>) -> Self {
        let args: &[&str] = match flavor {
            Flavor::Hermes => &["skills", "list"],
            Flavor::Pi => &["list"],
        };
        Self {
            agent: agent.into(),
            flavor,
            configured: program.into(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            extra_env: Vec::new(),
            parent_env: std::env::vars_os().collect(),
            cwd: PathBuf::from("/"),
            timeout: DEFAULT_TIMEOUT,
            max_stdout: DEFAULT_MAX_STDOUT,
            allow_privileged: false,
            unsupported: None,
        }
    }

    /// A Hermes probe from the instance configuration. Only the local transport has a command path of its own: over
    /// SSH or in a container the probe reports `Unsupported` instead of running `ssh` or `docker`.
    #[must_use]
    pub fn hermes(cfg: &HermesInstanceConfig) -> Self {
        let mut probe = Self::new(cfg.id.clone(), Flavor::Hermes, cfg.program.clone());
        match &cfg.transport {
            Transport::Local => {
                if let Some(home) = &cfg.home {
                    probe.extra_env.push(("HERMES_HOME".to_owned(), home.display().to_string()));
                }
            }
            _ => probe.unsupported = Some("a remote Hermes instance has no local listing command".to_owned()),
        }
        probe
    }

    /// A Pi probe: `pi list` with the configured `program`.
    #[must_use]
    pub fn pi(agent: impl Into<String>, program: impl Into<String>) -> Self {
        Self::new(agent, Flavor::Pi, program)
    }

    /// Lists the skills of one Hermes profile (`hermes -p <profile> skills list`). A profile name that is not a safe
    /// name makes the probe `Refused`.
    #[must_use]
    pub fn with_profile(mut self, profile: &str) -> Self {
        if self.flavor == Flavor::Hermes && valid_name(profile) {
            self.args = ["-p", profile, "skills", "list"].map(str::to_owned).to_vec();
        } else {
            self.unsupported = Some(format!("not a usable profile name: {profile:?}"));
        }
        self
    }

    /// Replaces the parent environment the allow-list is applied to (the default is this process's environment).
    #[must_use]
    pub fn with_parent_env(mut self, env: Vec<(OsString, OsString)>) -> Self {
        self.parent_env = env;
        self
    }

    /// Another timeout (the default is [`DEFAULT_TIMEOUT`]).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Another stdout cap (the default is [`DEFAULT_MAX_STDOUT`]).
    #[must_use]
    pub fn with_max_stdout(mut self, bytes: usize) -> Self {
        self.max_stdout = bytes;
        self
    }

    /// Allows running as root (off by default; the probe refuses a privileged user).
    #[must_use]
    pub fn allow_privileged(mut self, allow: bool) -> Self {
        self.allow_privileged = allow;
        self
    }

    /// Working directory of the child (default `/`, so no project-scoped listing leaks into the inventory).
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = cwd.into();
        self
    }

    /// The agent id the probe belongs to.
    #[must_use]
    pub fn agent(&self) -> &str {
        &self.agent
    }

    /// The configured executable resolved to an absolute path.
    pub fn configured_path(&self) -> Result<PathBuf, CapabilityError> {
        if let Some(why) = &self.unsupported {
            return Err(CapabilityError::Unsupported(why.clone()));
        }
        let path =
            self.parent_env.iter().find(|(name, _)| name == "PATH").map(|(_, value)| value.as_os_str());
        resolve_program(&self.configured, path)
    }

    /// Runs the configured command and parses its output. Never returns a partial inventory.
    pub async fn probe(&self) -> Result<Vec<Capability>, CapabilityError> {
        let text = self.run_configured().await?;
        let parsed = match self.flavor {
            Flavor::Hermes => parse_hermes(&text)?,
            Flavor::Pi => parse_pi(&text)?,
        };
        parsed.into_items()
    }

    /// Runs the configured command and returns its cleaned-up stdout text.
    pub async fn run_configured(&self) -> Result<String, CapabilityError> {
        let program = self.configured_path()?;
        self.run(&program).await
    }

    /// Runs `requested` with the probe's arguments, but only when it is the configured executable (same file after
    /// resolving symlinks). A relative path or any other binary is `Refused`.
    pub async fn run_program(&self, requested: &Path) -> Result<String, CapabilityError> {
        authorize(requested, &self.configured_path()?)?;
        self.run(requested).await
    }

    async fn run(&self, program: &Path) -> Result<String, CapabilityError> {
        if let Some(why) = &self.unsupported {
            return Err(CapabilityError::Unsupported(why.clone()));
        }
        check_unprivileged(rustix::process::geteuid().is_root(), self.allow_privileged)?;
        let mut command = Command::new(program);
        command
            .args(&self.args)
            .env_clear()
            .envs(child_env(self.parent_env.iter().cloned(), &self.extra_env))
            .current_dir(&self.cwd)
            .process_group(0)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run_command(command, self.timeout, self.max_stdout)
            .await
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }
}

impl InventorySource for CapabilityProbe {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Capability>, CapabilityError>> {
        Box::pin(self.probe())
    }
}
