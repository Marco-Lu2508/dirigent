//! Preflight: how ready an agent is on this host. Level 0 reads files only; levels 1 to 3 start the agent.
//!
//! Every run returns an [`AgentStatus`] whose `login` list is never empty: announced methods first, then declared
//! terminal flows, then environment variable names, then the documentation link.

mod catalog_view;
mod local;

pub use catalog_view::login_options;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dirigent_acp::{AcpError, AcpProbe, AgentCommand, ProbeOptions, ProbeReport};
use dirigent_types::catalog::{
    AgentSpec, AgentState, AgentStatus, AuthState, Availability, CheckItem, CheckStatus, Fix, PreflightLevel,
};
use futures::future::BoxFuture;
use tokio::process::Command;
use tokio::time::timeout;

use crate::install::{Installer, now_ms};
use crate::resolve::{NoSecrets, ResolvedLaunch, Resolver, SecretResolver};
use crate::runtime::Runtimes;

/// Starts an agent to ask what it can do. Production uses [`AcpProbe`]; tests script their own.
pub trait ProbeRunner: Send + Sync {
    /// Runs one probe. The agent process is gone when the future resolves.
    fn probe(
        &self,
        cmd: AgentCommand,
        cwd: PathBuf,
        opts: ProbeOptions,
    ) -> BoxFuture<'_, Result<ProbeReport, AcpError>>;
}

impl ProbeRunner for AcpProbe {
    fn probe(
        &self,
        cmd: AgentCommand,
        cwd: PathBuf,
        opts: ProbeOptions,
    ) -> BoxFuture<'_, Result<ProbeReport, AcpError>> {
        Box::pin(AcpProbe::run(cmd, cwd, opts))
    }
}

/// Free bytes on the file system that holds a path, or `None` when that is unknown.
pub type DiskFn = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

/// Below this much free space the disk check fails.
const MIN_FREE_BYTES: u64 = 256 * 1024 * 1024;
/// How long `--version` may run before its check warns.
const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the ACP handshake may take before it counts as broken.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

/// Runs health checks for catalog entries. Cheap to clone behind an `Arc`.
pub struct Preflight {
    installer: Arc<Installer>,
    resolver: Arc<Resolver>,
    runtimes: Arc<Runtimes>,
    probe: Arc<dyn ProbeRunner>,
    secrets: Arc<dyn SecretResolver>,
    disk: Option<DiskFn>,
    version_timeout: Duration,
    search_path: Option<OsString>,
}

impl Preflight {
    /// Checks with no secrets and no disk-space source. Add them with the `with_*` methods.
    #[must_use]
    pub fn new(
        installer: Arc<Installer>,
        resolver: Arc<Resolver>,
        runtimes: Arc<Runtimes>,
        probe: Arc<dyn ProbeRunner>,
    ) -> Self {
        Self {
            installer,
            resolver,
            runtimes,
            probe,
            secrets: Arc::new(NoSecrets),
            disk: None,
            version_timeout: VERSION_TIMEOUT,
            search_path: None,
        }
    }

    /// Searches this `PATH` for system programs and hints instead of the process's. Tests use it.
    #[must_use]
    pub fn with_search_path(mut self, path: OsString) -> Self {
        self.search_path = Some(path);
        self
    }

    /// The search path level 0 uses: the injected one, else the process's `PATH`.
    pub(super) fn path(&self) -> OsString {
        self.search_path.clone().or_else(|| std::env::var_os("PATH")).unwrap_or_default()
    }

    /// Supplies the secret environment values that launches receive. Without it, probes run without them.
    #[must_use]
    pub fn with_secrets(mut self, secrets: Arc<dyn SecretResolver>) -> Self {
        self.secrets = secrets;
        self
    }

    /// Supplies the free-space source for the disk check. Without it the check is skipped.
    #[must_use]
    pub fn with_disk_space(mut self, disk: impl Fn(&Path) -> Option<u64> + Send + Sync + 'static) -> Self {
        self.disk = Some(Arc::new(disk));
        self
    }

    /// Changes how long `--version` may run before its check warns.
    #[must_use]
    pub fn with_version_timeout(mut self, timeout: Duration) -> Self {
        self.version_timeout = timeout;
        self
    }

    /// Checks `spec` up to `level`. A failure at one level stops the deeper levels; the result always carries
    /// the sign-in options.
    pub async fn run(&self, spec: &AgentSpec, state: &AgentState, level: PreflightLevel) -> AgentStatus {
        let depth = depth(level);
        let mut local = self.local(spec, state).await;
        let launch = local.launch.take();
        let mut auth = AuthState::Unknown;
        let mut report = None;
        if let (Some(launch), Availability::Ready) = (launch.as_ref(), local.availability) {
            if depth >= 1 {
                let (check, version) = self.version(launch).await;
                local.checks.push(check);
                if version.is_some() {
                    local.installed_version = version;
                }
            }
            if depth >= 2 {
                match self.handshake(launch, depth >= 3).await {
                    Ok(r) => {
                        local.checks.push(pass("handshake", "the agent completed the ACP handshake"));
                        if depth >= 3 {
                            let (sign_in, check) = auth_state(&r);
                            auth = sign_in;
                            local.checks.push(check);
                        }
                        if local.installed_version.is_none() {
                            local.installed_version.clone_from(&r.agent_version);
                        }
                        report = Some(r);
                    }
                    Err(e) => {
                        local.checks.push(fail(
                            "handshake",
                            format!("the agent failed its handshake: {e}"),
                            Some(Fix::Refresh),
                        ));
                        local.availability = Availability::Broken;
                    }
                }
            }
        }
        let announced = report.as_ref().map_or_else(Vec::new, |r| r.auth_methods.clone());
        AgentStatus {
            agent_id: spec.id.clone(),
            availability: local.availability,
            auth,
            origin: local.origin,
            installed_version: local.installed_version,
            pinned_version: state.pinned_version.clone(),
            update: None,
            methods: catalog_view::methods(spec, &self.installer.platform),
            checks: local.checks,
            login: catalog_view::login_options(spec, &announced),
            checked_at_ms: Some(now_ms()),
        }
    }

    /// Level 1: runs the resolved program with `--version`. Only a line of output is an answer; a hang warns.
    /// The probe runs with a cleared environment plus the launch's allowlisted variables only.
    async fn version(&self, launch: &ResolvedLaunch) -> (CheckItem, Option<String>) {
        let mut cmd = Command::new(&launch.command.program);
        cmd.arg("--version")
            .env_clear()
            .envs(launch.command.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        match timeout(self.version_timeout, cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                match text.lines().map(str::trim).find(|l| !l.is_empty()) {
                    Some(line) => (pass("exec", format!("version {line}")), Some(line.to_owned())),
                    None => (warn("exec", "--version printed nothing"), None),
                }
            }
            Ok(Ok(out)) => (warn("exec", format!("--version exited with {}", out.status)), None),
            Ok(Err(e)) => (warn("exec", format!("could not run --version: {e}")), None),
            Err(_) => (
                warn(
                    "exec",
                    format!("--version did not finish within {} ms", self.version_timeout.as_millis()),
                ),
                None,
            ),
        }
    }

    /// Levels 2 and 3: one probe. `new_session` also asks for a session, which reveals sign-in.
    async fn handshake(&self, launch: &ResolvedLaunch, new_session: bool) -> Result<ProbeReport, String> {
        let opts = ProbeOptions { timeout: HANDSHAKE_TIMEOUT, new_session };
        self.probe.probe(launch.command.clone(), std::env::temp_dir(), opts).await.map_err(|e| e.to_string())
    }
}

/// The sign-in state a session probe revealed, with its check.
fn auth_state(report: &ProbeReport) -> (AuthState, CheckItem) {
    if report.auth_required {
        (AuthState::Unauthenticated, fail("auth", "the agent needs a sign-in", Some(Fix::SignIn)))
    } else {
        (AuthState::NotRequired, pass("auth", "no sign-in needed"))
    }
}

fn depth(level: PreflightLevel) -> u8 {
    match level {
        PreflightLevel::Local => 0,
        PreflightLevel::Probe => 1,
        PreflightLevel::Handshake => 2,
        PreflightLevel::Session => 3,
    }
}

fn check(id: &str, status: CheckStatus, message: impl Into<String>, fix: Option<Fix>) -> CheckItem {
    CheckItem { id: id.to_owned(), status, message: message.into(), fix }
}

fn pass(id: &str, message: impl Into<String>) -> CheckItem {
    check(id, CheckStatus::Pass, message, None)
}

fn warn(id: &str, message: impl Into<String>) -> CheckItem {
    check(id, CheckStatus::Warn, message, None)
}

fn fail(id: &str, message: impl Into<String>, fix: Option<Fix>) -> CheckItem {
    check(id, CheckStatus::Fail, message, fix)
}
