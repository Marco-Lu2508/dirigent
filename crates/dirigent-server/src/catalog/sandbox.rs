//! Sandboxed sessions: turns the settings into a container manager, and starts agents in the workspace's container.
//!
//! The manager is built from the settings when a session asks for it and rebuilt when they change, so a new
//! endpoint or image applies to the next session. The engine is a seam: production uses the Engine API, tests
//! bring an in-memory engine through [`EngineFactory`].

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use dirigent_acp::{AgentCommand, AttachedStream};
use dirigent_drivers::DriverError;
use dirigent_drivers::acp::Attach;
use dirigent_drivers::sandbox::{
    CheckItem, Clock, ContainerInfo, Endpoint, Engine, ExecSpec, SandboxConfig, SandboxError, SandboxManager,
    SystemClock, validate_endpoint,
};
use dirigent_types::{SandboxMode, SandboxSettings};
use futures::future::BoxFuture;

use crate::settings::SettingsService;

/// The image a container runs when the settings name none.
pub const DEFAULT_IMAGE: &str = "debian:stable-slim";

/// What the server needs from a container manager, whatever engine is behind it.
pub trait SandboxRuntime: Send + Sync {
    /// Runs `spec` in the container of `workspace` and returns the agent's streams.
    fn exec<'a>(
        &'a self,
        workspace: &'a Path,
        spec: ExecSpec,
    ) -> BoxFuture<'a, Result<AttachedStream, SandboxError>>;
    /// Ensures the container of `workspace` is running and returns its name.
    fn ensure<'a>(&'a self, workspace: &'a Path) -> BoxFuture<'a, Result<String, SandboxError>>;
    /// The containers this manager keeps.
    fn containers(&self) -> Vec<ContainerInfo>;
    /// The mount checks for `dir`.
    fn check(&self, dir: &Path) -> Vec<CheckItem>;
    /// The content of `file` as the container of `workspace` sees it.
    fn read_file<'a>(
        &'a self,
        workspace: &'a Path,
        file: &'a Path,
    ) -> BoxFuture<'a, Result<String, SandboxError>>;
    /// Stops the container of `workspace`; whether there was one.
    fn stop<'a>(&'a self, workspace: &'a Path) -> BoxFuture<'a, Result<bool, SandboxError>>;
}

impl<E: Engine, C: Clock> SandboxRuntime for Arc<SandboxManager<E, C>> {
    fn exec<'a>(
        &'a self,
        workspace: &'a Path,
        spec: ExecSpec,
    ) -> BoxFuture<'a, Result<AttachedStream, SandboxError>> {
        Box::pin(SandboxManager::exec(self, workspace, spec))
    }

    fn ensure<'a>(&'a self, workspace: &'a Path) -> BoxFuture<'a, Result<String, SandboxError>> {
        Box::pin(SandboxManager::ensure(self, workspace, &[]))
    }

    fn containers(&self) -> Vec<ContainerInfo> {
        SandboxManager::containers(self)
    }

    fn check(&self, dir: &Path) -> Vec<CheckItem> {
        SandboxManager::check(self, dir)
    }

    fn read_file<'a>(
        &'a self,
        workspace: &'a Path,
        file: &'a Path,
    ) -> BoxFuture<'a, Result<String, SandboxError>> {
        Box::pin(SandboxManager::read_file(self, workspace, file))
    }

    fn stop<'a>(&'a self, workspace: &'a Path) -> BoxFuture<'a, Result<bool, SandboxError>> {
        Box::pin(SandboxManager::stop_workspace(self, workspace))
    }
}

/// Builds the manager for a validated configuration.
pub trait EngineFactory: Send + Sync {
    /// A manager over the engine for `endpoint`.
    ///
    /// # Errors
    ///
    /// [`SandboxError::Unsupported`] when this build cannot reach that kind of engine.
    fn manager(
        &self,
        config: SandboxConfig,
        endpoint: &Endpoint,
        instance: &str,
        data_dir: &Path,
    ) -> Result<Arc<dyn SandboxRuntime>, SandboxError>;
}

/// The production factory: the Docker Engine API through `bollard`, when the build has it.
pub struct DefaultEngines;

impl EngineFactory for DefaultEngines {
    fn manager(
        &self,
        config: SandboxConfig,
        endpoint: &Endpoint,
        instance: &str,
        data_dir: &Path,
    ) -> Result<Arc<dyn SandboxRuntime>, SandboxError> {
        #[cfg(feature = "sandbox")]
        {
            let engine = dirigent_drivers::sandbox::BollardEngine::connect(endpoint)?;
            let manager = SandboxManager::new(config, instance, data_dir.to_path_buf(), engine, SystemClock)?;
            Ok(Arc::new(Arc::new(manager)))
        }
        #[cfg(not(feature = "sandbox"))]
        {
            let _ = (config, endpoint, instance, data_dir);
            Err(SandboxError::Unsupported("this build of Dirigent has no sandbox support".to_owned()))
        }
    }
}

/// Wraps an engine of a test or an embedder in a manager with the system clock.
pub fn manager_over<E: Engine>(
    engine: E,
    config: SandboxConfig,
    instance: &str,
    data_dir: &Path,
) -> Result<Arc<dyn SandboxRuntime>, SandboxError> {
    let manager = SandboxManager::new(config, instance, data_dir.to_path_buf(), engine, SystemClock)?;
    Ok(Arc::new(Arc::new(manager)))
}

/// The sandbox of this server: settings in, manager out.
pub struct SandboxHub {
    settings: Arc<SettingsService>,
    factory: Arc<dyn EngineFactory>,
    data_dir: PathBuf,
    instance: String,
    /// Whether a session without an explicit choice defaults to a container (`DIRIGENT_SANDBOX_DEFAULT`).
    sandbox_default: bool,
    current: Mutex<Vec<(SandboxConfig, Arc<dyn SandboxRuntime>)>>,
}

impl SandboxHub {
    /// A hub for the instance `instance` whose agents and runtimes live under `data_dir`. `sandbox_default`
    /// is the documented opt-out switch for the default-on behaviour (`DIRIGENT_SANDBOX_DEFAULT=0`).
    #[must_use]
    pub fn new(
        settings: Arc<SettingsService>,
        factory: Arc<dyn EngineFactory>,
        data_dir: PathBuf,
        instance: String,
        sandbox_default: bool,
    ) -> Self {
        Self { settings, factory, data_dir, instance, sandbox_default, current: Mutex::new(Vec::new()) }
    }

    /// Whether a session without an explicit choice runs in a container.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.settings.get().sandbox.mode == SandboxMode::On
    }

    /// Whether a session with the request's `choice` runs in a container.
    #[must_use]
    pub fn wanted(&self, choice: Option<bool>) -> bool {
        choice.unwrap_or_else(|| self.enabled())
    }

    /// Whether a session with no explicit choice and `sandbox.mode` off still defaults to a container.
    /// `DIRIGENT_SANDBOX_DEFAULT=0` is the documented way to accompany the default off; the directory then
    /// runs the session on the host without the fallback warning.
    #[must_use]
    pub fn default_wanted(&self) -> bool {
        self.sandbox_default
    }

    /// The manager for the current settings, without any agent install roots.
    ///
    /// # Errors
    ///
    /// The settings name no endpoint, the endpoint is refused, or this build cannot reach it.
    pub fn runtime(&self) -> Result<Arc<dyn SandboxRuntime>, SandboxError> {
        let config = config_of(&self.settings.get().sandbox, &self.data_dir)?;
        self.cached(config)
    }

    /// The manager for one agent's session: its container mounts only that agent's own home (and the
    /// directory of its own program, when the program lives under `agents/<id>/`), never the whole
    /// `data_dir/agents` tree, so one agent cannot read another agent's credentials.
    ///
    /// # Errors
    ///
    /// The settings name no endpoint, the endpoint is refused, or this build cannot reach it.
    pub fn runtime_for_agent(
        &self,
        agent: &dirigent_types::AgentId,
        program: Option<&Path>,
    ) -> Result<Arc<dyn SandboxRuntime>, SandboxError> {
        let mut config = config_of(&self.settings.get().sandbox, &self.data_dir)?;
        config.install_roots = agent_install_roots(&self.data_dir, agent, program);
        self.cached(config)
    }

    /// The cached manager for `config`, building it through the factory on a miss.
    fn cached(&self, config: SandboxConfig) -> Result<Arc<dyn SandboxRuntime>, SandboxError> {
        let endpoint = validate_endpoint(&config)?;
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, runtime)) = current.iter().find(|(known, _)| *known == config) {
            return Ok(Arc::clone(runtime));
        }
        let runtime = self.factory.manager(config.clone(), &endpoint, &self.instance, &self.data_dir)?;
        current.retain(|(known, _)| known.endpoint == config.endpoint);
        current.push((config, Arc::clone(&runtime)));
        Ok(runtime)
    }

    /// The manager of the last session that used one, without building a new one.
    #[must_use]
    pub fn existing(&self) -> Option<Arc<dyn SandboxRuntime>> {
        let current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        current.last().map(|(_, r)| Arc::clone(r))
    }
}

/// The read-only install roots one agent's container may see: its own `home/` and, when its program lives
/// under `agents/<id>/`, that program's directory. Nothing else — in particular not `data_dir/agents` as a
/// whole and not any other agent's home, where login credentials live.
#[must_use]
pub fn agent_install_roots(
    data_dir: &Path,
    agent: &dirigent_types::AgentId,
    program: Option<&Path>,
) -> Vec<PathBuf> {
    let agent_dir = data_dir.join("agents").join(agent.as_str());
    let mut roots = Vec::new();
    let home = agent_dir.join("home");
    if home.is_dir() {
        roots.push(home);
    }
    if let Some(dir) = program.and_then(Path::parent)
        && dir.starts_with(&agent_dir)
        && dir.is_dir()
        && !roots.contains(&dir.to_path_buf())
    {
        roots.push(dir.to_path_buf());
    }
    roots
}

/// The sandbox configuration the settings describe.
///
/// # Errors
///
/// [`SandboxError::Endpoint`] when no endpoint is set; [`SandboxError::Config`] for an unreadable limit.
pub fn config_of(settings: &SandboxSettings, _data_dir: &Path) -> Result<SandboxConfig, SandboxError> {
    let endpoint = settings
        .endpoint
        .clone()
        .filter(|e| !e.trim().is_empty())
        .ok_or_else(|| SandboxError::Endpoint("no sandbox endpoint is set".to_owned()))?;
    let mut config =
        SandboxConfig::new(endpoint, settings.image.clone().unwrap_or_else(|| DEFAULT_IMAGE.to_owned()));
    config.allow_plain_tcp = settings.allow_plain_tcp;
    config.allow_host_socket_override = settings.allow_host_socket;
    config.network.clone_from(&settings.network);
    config.idle_minutes = u64::from(settings.idle_minutes);
    if let Some(memory) = &settings.memory {
        config.memory_bytes = parse_bytes(memory)?;
    }
    if let Some(cpus) = &settings.cpus {
        let cpus: f64 = cpus
            .trim()
            .parse()
            .map_err(|_| SandboxError::Config(format!("cpus `{cpus}` is not a number")))?;
        #[allow(clippy::cast_possible_truncation)]
        let nano = (cpus * 1e9).round() as i64;
        config.nano_cpus = nano;
    }
    if let Some(pids) = settings.pids {
        config.pids_limit = i64::from(pids);
    }
    // No install roots here: the generic manager (status, check, scripts) mounts none. A session's manager
    // comes from `runtime_for_agent`, which scopes the roots to that agent alone.
    Ok(config)
}

/// `4g`, `512m`, `64k` or a plain number of bytes.
fn parse_bytes(text: &str) -> Result<i64, SandboxError> {
    let text = text.trim().to_ascii_lowercase();
    let (digits, scale) = match text.chars().last() {
        Some('g') => (&text[..text.len() - 1], 1024_i64.pow(3)),
        Some('m') => (&text[..text.len() - 1], 1024_i64.pow(2)),
        Some('k') => (&text[..text.len() - 1], 1024),
        _ => (text.as_str(), 1),
    };
    digits
        .trim()
        .parse::<i64>()
        .ok()
        .and_then(|n| n.checked_mul(scale))
        .ok_or_else(|| SandboxError::Config(format!("memory `{text}` is not a size")))
}

/// Starts an agent in the container of its workspace.
pub struct SandboxAttach {
    /// The manager that owns the containers.
    pub runtime: Arc<dyn SandboxRuntime>,
}

impl Attach for SandboxAttach {
    fn attach<'a>(
        &'a self,
        command: &'a AgentCommand,
        cwd: &'a Path,
    ) -> BoxFuture<'a, Result<AttachedStream, DriverError>> {
        Box::pin(async move {
            let spec = ExecSpec {
                cwd: cwd.to_path_buf(),
                program: command.program.clone(),
                args: command.args.clone(),
                env: command.env.clone(),
            };
            self.runtime.exec(cwd, spec).await.map_err(|err| DriverError::Spawn(err.to_string()))
        })
    }
}

/// A stable, name-safe id of this Dirigent instance, from its data directory: containers of other instances are
/// never touched.
#[must_use]
pub fn instance_id(data_dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(data_dir.as_os_str().as_encoded_bytes());
    let mut id = String::with_capacity(12);
    for byte in digest.iter().take(6) {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// Checks the sandbox section of the settings before it is saved: an endpoint that is set must pass the endpoint
/// rules (no host Docker socket unless the operator allows it, TLS for TCP).
///
/// # Errors
///
/// [`SandboxError::Endpoint`] with the reason.
pub fn validate_settings(settings: &SandboxSettings) -> Result<(), SandboxError> {
    let Some(endpoint) = settings.endpoint.as_ref().filter(|e| !e.trim().is_empty()) else {
        return Ok(());
    };
    let mut config = SandboxConfig::new(endpoint.clone(), DEFAULT_IMAGE);
    config.allow_plain_tcp = settings.allow_plain_tcp;
    config.allow_host_socket_override = settings.allow_host_socket;
    validate_endpoint(&config).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::AgentId;

    /// The generic configuration mounts no install tree at all: neither the whole `agents/` directory nor
    /// `runtimes/` may ride into every container.
    #[test]
    fn generic_config_mounts_no_install_roots() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("agents")).expect("agents dir");
        std::fs::create_dir_all(dir.path().join("runtimes")).expect("runtimes dir");
        let settings = SandboxSettings {
            endpoint: Some("unix:///tmp/dirigent-test.sock".to_owned()),
            ..SandboxSettings::default()
        };
        let config = config_of(&settings, dir.path()).expect("config");
        assert!(
            config.install_roots.is_empty(),
            "generic config must mount no install roots: {:?}",
            config.install_roots
        );
    }

    /// One agent's container sees only its own home (and its own program directory) — a foreign agent's home,
    /// which holds login credentials, is never a mount root.
    #[test]
    fn agent_roots_are_scoped_to_the_own_agent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let own_home = dir.path().join("agents").join("alpha").join("home");
        let foreign_home = dir.path().join("agents").join("beta").join("home");
        let own_bin = dir.path().join("agents").join("alpha").join("v1").join("bin");
        let foreign_bin = dir.path().join("agents").join("beta").join("v2").join("bin");
        for path in [&own_home, &foreign_home, &own_bin, &foreign_bin] {
            std::fs::create_dir_all(path).expect("agent dir");
        }
        let program = own_bin.join("alpha");
        let roots = agent_install_roots(dir.path(), &AgentId::new("alpha"), Some(&program));
        assert_eq!(roots, vec![own_home.clone(), own_bin.clone()]);
        assert!(!roots.contains(&foreign_home), "foreign credentials must not be mounted");
        assert!(!roots.contains(&foreign_bin));
        assert!(!roots.contains(&dir.path().join("agents")), "the whole agents tree must never be mounted");

        // A system program contributes no root; the own home stays the only mount.
        let roots =
            agent_install_roots(dir.path(), &AgentId::new("alpha"), Some(Path::new("/usr/bin/alpha")));
        assert_eq!(roots, vec![own_home]);
    }
}
