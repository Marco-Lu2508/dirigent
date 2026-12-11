//! The catalog service: the entries (built-ins, the agents file, user-added agents) with their overrides and
//! health, the install jobs, and the events that announce changes. Mutations live in `service/ops.rs`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use dirigent_catalog::import::RegistryClient;
use dirigent_catalog::{Installer, Jobs, Preflight, ProbeRunner, ResolvedLaunch, Resolver, UpdateChecker};
use dirigent_drivers::AgentDriver;
use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
use dirigent_store::Store;
use dirigent_types::{
    AgentId, AgentInfo, AgentSpec, AgentState, AgentStatus, AuthState, Availability, CatalogEntry,
    CatalogEvent, PreflightLevel, SourcePreference,
};
use tokio::sync::watch;

use super::directory::DirectoryError;
use super::events::{Clock, SystemClock, forward_jobs, publish};
use super::secrets::ServerSecrets;
use crate::config::ServerConfig;
use crate::hub::EventHub;

mod ops;
pub(crate) mod parts;
mod registry;

/// The npm registry install and update checks use unless the operator names another.
pub const DEFAULT_NPM_REGISTRY: &str = "https://registry.npmjs.org";
/// The `PyPI` JSON API base update checks use.
pub const DEFAULT_PYPI_INDEX: &str = "https://pypi.org/pypi";

/// What a test or `main` may replace. Every field has a production default.
#[derive(Default)]
pub struct CatalogOptions {
    /// Entries of the agents file (and the demo agent), already converted; `source` must be `File`.
    pub file_agents: Vec<AgentSpec>,
    /// Runs the level-2 and level-3 probes; default [`AcpProbe`].
    pub probe: Option<Arc<dyn ProbeRunner>>,
    /// Searched for system programs instead of the process's `PATH`.
    pub search_path: Option<OsString>,
    /// npm registry for installs and update checks.
    pub npm_registry: Option<String>,
    /// `PyPI` JSON API base for update checks.
    pub pypi_index: Option<String>,
    /// Where the ACP registry snapshot comes from.
    pub registry_url: Option<String>,
    /// Time for job-event coalescing.
    pub clock: Option<Arc<dyn Clock>>,
    /// Secret values; default: the process environment and the secrets store of the data directory.
    pub secrets: Option<Arc<ServerSecrets>>,
    /// The container engine of sandboxed sessions; default: the Engine API when the build has it.
    pub engines: Option<Arc<dyn super::sandbox::EngineFactory>>,
}

/// One entry with everything the service tracks about it.
#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) spec: AgentSpec,
    pub(crate) state: AgentState,
    pub(crate) status: AgentStatus,
    pub(crate) editable: bool,
    /// A level-0 check has run since start; before that `available` is unknown, hence false.
    pub(crate) checked: bool,
}

impl Entry {
    pub(crate) fn new(spec: AgentSpec, state: AgentState, editable: bool) -> Self {
        let status = unchecked(&spec.id);
        Self { spec, state, status, editable, checked: false }
    }

    pub(crate) fn info(&self) -> AgentInfo {
        AgentInfo {
            id: self.spec.id.clone(),
            name: self.spec.name.clone(),
            protocol: self.spec.protocol,
            available: self.checked && self.state.enabled && self.status.availability == Availability::Ready,
            description: (!self.spec.description.is_empty()).then(|| self.spec.description.clone()),
            runtime: None,
        }
    }

    pub(crate) fn view(&self) -> CatalogEntry {
        CatalogEntry {
            info: self.info(),
            spec: self.spec.clone(),
            status: self.status.clone(),
            state: self.state.clone(),
            editable: self.editable,
        }
    }
}

/// The status of an entry that was never checked.
fn unchecked(id: &AgentId) -> AgentStatus {
    AgentStatus {
        agent_id: id.clone(),
        availability: Availability::NeedsInstall,
        auth: AuthState::Unknown,
        origin: None,
        installed_version: None,
        pinned_version: None,
        update: None,
        methods: Vec::new(),
        checks: Vec::new(),
        login: Vec::new(),
        checked_at_ms: None,
    }
}

/// The overrides of an agent the user never touched.
#[must_use]
pub fn default_state() -> AgentState {
    AgentState {
        enabled: true,
        pinned_version: None,
        hold: false,
        source_preference: SourcePreference::Auto,
        method: None,
        args: None,
        env: std::collections::BTreeMap::new(),
        secret_names: Vec::new(),
    }
}

/// The catalog: construct it once, share the `Arc`.
pub struct CatalogService {
    pub(crate) store: Arc<Store>,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) secrets: Arc<ServerSecrets>,
    pub(crate) installer: Arc<Installer>,
    pub(crate) resolver: Arc<Resolver>,
    pub(crate) preflight: Arc<Preflight>,
    /// The runner of level-3 probes, for sign-in state and controls.
    pub(crate) probe: Arc<dyn ProbeRunner>,
    /// Running and finished terminal sign-ins.
    pub(crate) logins: super::logins::Logins,
    pub(crate) jobs: Jobs,
    /// Built on first use: an HTTP client costs more than the whole constructor may take.
    updates: OnceLock<UpdateChecker>,
    updates_cfg: (String, String),
    registry: OnceLock<Option<RegistryClient>>,
    registry_cfg: (PathBuf, String),
    pub(crate) entries: Mutex<Vec<Entry>>,
    done: watch::Sender<bool>,
}

impl CatalogService {
    /// Builds the service from the store and the embedded catalog. Does no I/O beyond the store and the secrets
    /// key file, and starts no health check: call [`CatalogService::spawn_preflight`] once the server listens.
    #[must_use]
    pub fn new(config: &ServerConfig, store: Arc<Store>, hub: Arc<EventHub>) -> Arc<Self> {
        Self::with_options(config, store, hub, CatalogOptions::default())
    }

    /// Like [`CatalogService::new`] with replaced parts.
    #[must_use]
    pub fn with_options(
        config: &ServerConfig,
        store: Arc<Store>,
        hub: Arc<EventHub>,
        options: CatalogOptions,
    ) -> Arc<Self> {
        let secrets =
            options.secrets.clone().unwrap_or_else(|| Arc::new(ServerSecrets::open(&config.data_dir)));
        let parts = parts::Parts::build(config, &store, &options, &secrets);
        let entries = parts::load_entries(&store, options.file_agents);
        let (done, _) = watch::channel(false);
        let service = Arc::new(Self {
            store,
            hub: Arc::clone(&hub),
            secrets,
            installer: parts.installer,
            resolver: parts.resolver,
            preflight: parts.preflight,
            probe: parts.probe,
            logins: super::logins::Logins::default(),
            jobs: Jobs::new(),
            updates: OnceLock::new(),
            updates_cfg: (parts.npm_registry, parts.pypi_index),
            registry: OnceLock::new(),
            registry_cfg: parts.registry_cfg,
            entries: Mutex::new(entries),
            done,
        });
        if tokio::runtime::Handle::try_current().is_ok() {
            let clock = options.clock.unwrap_or_else(|| Arc::new(SystemClock::new()));
            tokio::spawn(forward_jobs(service.jobs.subscribe(), hub, clock));
        }
        service
    }

    pub(crate) fn update_checker(&self) -> &UpdateChecker {
        let (npm, pypi) = &self.updates_cfg;
        self.updates.get_or_init(|| UpdateChecker::new(npm.clone(), pypi.clone()))
    }

    pub(crate) fn registry_client(&self) -> Option<&RegistryClient> {
        let (dir, url) = &self.registry_cfg;
        self.registry.get_or_init(|| RegistryClient::new(dir.clone(), url.clone()).ok()).as_ref()
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        // INVARIANT: no code path panics while holding this lock; recover the data anyway.
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The install jobs.
    #[must_use]
    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Every entry with its status and overrides. Secret values are not part of an entry: only their names.
    #[must_use]
    pub fn entries(&self) -> Vec<CatalogEntry> {
        self.lock().iter().map(Entry::view).collect()
    }

    /// One entry.
    ///
    /// # Errors
    ///
    /// [`DirectoryError::NotFound`] for an unknown id.
    pub fn entry(&self, id: &AgentId) -> Result<CatalogEntry, DirectoryError> {
        self.lock()
            .iter()
            .find(|e| e.spec.id == *id)
            .map(Entry::view)
            .ok_or_else(|| DirectoryError::NotFound(id.clone()))
    }

    /// Every agent as sessions see it; `available` comes from the last level-0 check, and is false for a disabled
    /// agent or one that was never checked.
    #[must_use]
    pub fn infos(&self) -> Vec<AgentInfo> {
        self.lock().iter().map(Entry::info).collect()
    }

    /// A driver that starts the agent with the launch the resolver builds now. `attach` is the sandbox
    /// attach for a session that runs in the workspace's container (`None` starts a plain host process);
    /// resume and fork pass the attach their stored sandbox choice resolves to, so a sandboxed session
    /// never comes back unsandboxed. The launch's `client_fs` quirk travels with the driver either way.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown id; `Unavailable` for a disabled agent, one that is not installed or an entry
    /// without a program.
    pub fn driver_for(
        &self,
        id: &AgentId,
        attach: Option<Arc<dyn dirigent_drivers::acp::Attach>>,
    ) -> Result<Arc<dyn AgentDriver>, DirectoryError> {
        let (info, launch) = self.launch_for(id)?;
        let client_fs = launch.client_fs;
        let config = AcpAgentConfig { info, command: launch.command };
        let driver = match attach {
            Some(attach) => AcpDriver::with_attach(config, attach),
            None => AcpDriver::new(config),
        };
        Ok(Arc::new(driver.with_client_fs(client_fs)))
    }

    /// The launch the resolver builds now, with the agent as sessions list it.
    ///
    /// # Errors
    ///
    /// As [`CatalogService::driver_for`].
    pub fn launch_for(&self, id: &AgentId) -> Result<(AgentInfo, ResolvedLaunch), DirectoryError> {
        let entry = self.lock().iter().find(|e| e.spec.id == *id).cloned();
        let entry = entry.ok_or_else(|| DirectoryError::NotFound(id.clone()))?;
        if !entry.state.enabled {
            return Err(DirectoryError::Unavailable("agent is disabled".to_owned()));
        }
        let installed = self.installer.installed(id);
        let launch = self
            .resolver
            .resolve(&entry.spec, &entry.state, installed.as_ref(), self.secrets.as_ref())
            .map_err(|err| DirectoryError::Unavailable(err.to_string()))?;
        let mut info = entry.info();
        info.available = true;
        Ok((info, launch))
    }

    /// Like [`CatalogService::driver_for`] for a session about to start: an entry whose last check did not find it
    /// ready is checked again first, so an install made outside Dirigent counts and a broken one is refused.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown id; `Unavailable` when the agent is disabled or still cannot run.
    pub async fn prepare_driver(
        self: &Arc<Self>,
        id: &AgentId,
    ) -> Result<Arc<dyn AgentDriver>, DirectoryError> {
        let (info, launch) = self.prepare_launch(id).await?;
        let client_fs = launch.client_fs;
        let config = AcpAgentConfig { info, command: launch.command };
        Ok(Arc::new(AcpDriver::new(config).with_client_fs(client_fs)))
    }

    /// Like [`CatalogService::launch_for`], with the re-check of [`CatalogService::prepare_driver`].
    ///
    /// # Errors
    ///
    /// As [`CatalogService::prepare_driver`].
    pub async fn prepare_launch(
        self: &Arc<Self>,
        id: &AgentId,
    ) -> Result<(AgentInfo, ResolvedLaunch), DirectoryError> {
        let ready = |entry: &Entry| entry.checked && entry.status.availability == Availability::Ready;
        let known = self.lock().iter().find(|e| e.spec.id == *id).map(|e| (e.state.enabled, ready(e)));
        match known {
            None => return Err(DirectoryError::NotFound(id.clone())),
            Some((false, _)) => return Err(DirectoryError::Unavailable("agent is disabled".to_owned())),
            Some((true, false)) => {
                if let Some(status) = self.refresh(id, PreflightLevel::Local).await {
                    let why = match status.availability {
                        Availability::Ready => None,
                        Availability::NeedsInstall => Some("is not installed"),
                        Availability::NeedsRuntime => Some("needs a runtime that is not installed"),
                        Availability::Unsupported => Some("is not supported on this platform"),
                        Availability::Broken => Some("is broken"),
                    };
                    if let Some(why) = why {
                        return Err(DirectoryError::Unavailable(format!("{id} {why}")));
                    }
                }
            }
            Some((true, true)) => {}
        }
        let service = Arc::clone(self);
        let agent = id.clone();
        tokio::task::spawn_blocking(move || service.launch_for(&agent))
            .await
            .map_err(|err| DirectoryError::Internal(err.to_string()))?
    }

    /// Runs the level-0 check for every entry in one background task and publishes `CatalogEvent::Agent` for each
    /// entry whose status changed. Call it after the server listens.
    pub fn spawn_preflight(self: &Arc<Self>) {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let ids: Vec<AgentId> = service.lock().iter().map(|e| e.spec.id.clone()).collect();
            for id in ids {
                service.refresh(&id, PreflightLevel::Local).await;
            }
            let _ = service.done.send(true);
        });
    }

    /// Resolves once the first background check of every entry has finished.
    pub async fn preflight_finished(&self) {
        let mut rx = self.done.subscribe();
        let _ = rx.wait_for(|finished| *finished).await;
    }

    /// Re-checks one entry up to `level`, stores the result and publishes the entry when it changed.
    pub async fn refresh(&self, id: &AgentId, level: PreflightLevel) -> Option<AgentStatus> {
        let (spec, state) = {
            let entries = self.lock();
            let entry = entries.iter().find(|e| e.spec.id == *id)?;
            (entry.spec.clone(), entry.state.clone())
        };
        let status = self.preflight.run(&spec, &state, level).await;
        let changed = {
            let mut entries = self.lock();
            let entry = entries.iter_mut().find(|e| e.spec.id == *id)?;
            let changed = !entry.checked || differs(&entry.status, &status);
            entry.status = status.clone();
            entry.checked = true;
            changed.then(|| entry.view())
        };
        if let Some(view) = changed {
            publish(&self.hub, CatalogEvent::Agent(Box::new(view)));
        }
        Some(status)
    }
}

/// Whether two statuses differ in anything but the time of the check.
fn differs(old: &AgentStatus, new: &AgentStatus) -> bool {
    let mut old = old.clone();
    old.checked_at_ms = new.checked_at_ms;
    old != *new
}
