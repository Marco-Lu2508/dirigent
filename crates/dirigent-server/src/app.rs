//! Application state and router assembly. Tests build the same app as `main.rs` through [`build_app`].

use std::ops::Deref;
use std::sync::{Arc, Weak};

use axum::Router;
use axum::routing::{get, post};
use dirigent_browser::BrowserService;
use dirigent_drivers::AgentDriver;
use dirigent_protocol::routes;
use dirigent_sched::notify::PushSender;
use dirigent_sched::notify::Resolver;
use dirigent_sched::scheduler::{Scheduler, WallClock};
use dirigent_store::Store;
use dirigent_types::{AgentId, AgentProtocol};

use crate::auth::PairLimiter;
use crate::capabilities_registry::CapabilityRegistry;
use crate::catalog::{AgentDirectory, CatalogDirectory, CatalogOptions, CatalogService, FixedDirectory};
use crate::config::ServerConfig;
use crate::guard::require_session;
use crate::history::HistoryHandle;
use crate::hooks::{SessionHook, all_hooks};
use crate::hub::EventHub;
use crate::logs::LogHandles;
use crate::scripts::ScriptRunner;
use crate::sessions::SessionManager;
use crate::settings::SettingsService;
use crate::share_limiter::ShareLimiter;

/// Test seams of the state: the scheduler's clock, the push sender and the push address resolver. `Default` is the
/// system clock, the HTTP sender and the system resolver, which is what the binary uses. Each seam changes only what
/// its name says. The resolver answers the address check of a push endpoint; a test passes a fixed answer so that no
/// real DNS lookup happens.
#[derive(Default)]
pub struct Seams {
    /// Clock of the scheduler; `None` is the system clock.
    pub clock: Option<Arc<dyn WallClock>>,
    /// Sender of the Web Push notifier; `None` is the HTTP sender.
    pub push_sender: Option<Arc<dyn PushSender>>,
    /// Resolver of push endpoint host names; `None` is the system resolver.
    pub resolver: Option<Arc<dyn Resolver>>,
    /// Seams of the orchestration services (spawner, clock, merge port, container engine).
    pub orch: crate::orch_state::OrchSeams,
    /// Seams of the desktop service (gate, Xvfb program and directories, frame source).
    pub desktop: crate::routes::desktop::DesktopSeams,
}

/// Shared state of the server, cloned into every handler and middleware: a cheap handle to [`AppParts`].
#[derive(Clone)]
pub struct AppState {
    inner: Arc<AppParts>,
}

impl Deref for AppState {
    type Target = AppParts;

    fn deref(&self) -> &AppParts {
        &self.inner
    }
}

/// The parts of the server state. The session manager refers back to them through a `Weak`, so dropping the last
/// [`AppState`] frees the stores, the hub and the session tasks.
pub struct AppParts {
    /// Runtime configuration.
    pub config: Arc<ServerConfig>,
    /// Durable state.
    pub store: Arc<Store>,
    /// Event sequence, replay and live fan-out.
    pub hub: Arc<EventHub>,
    /// Owner of every live session.
    pub sessions: Arc<SessionManager>,
    /// Pairing rate limiter.
    pub pair_limiter: Arc<PairLimiter>,
    /// Rate limiter of the public shared view, per client address and per link.
    pub share_limiter: Arc<ShareLimiter>,
    /// The settings document.
    pub settings: Arc<SettingsService>,
    /// Runner of project scripts.
    pub scripts: Arc<ScriptRunner>,
    /// The cross-agent history service.
    pub history: Arc<HistoryHandle>,
    /// Session exports: files and their single-use download tokens.
    pub exports: Arc<crate::exports::ExportStore>,
    /// The agent catalog; `None` for an app built without one (tests that bring their own drivers).
    pub catalog: Option<Arc<CatalogService>>,
    /// Containers for sandboxed sessions; present exactly when the catalog is.
    pub sandbox: Option<Arc<crate::catalog::SandboxHub>>,
    /// The git service: repository resolution, change events and the trusted roots.
    pub git: Arc<crate::git::GitService>,
    /// The project roots of the files service, keyed by project identifier.
    pub files: crate::files::FilesState,
    /// The log ring the log routes read, and the optional file sink.
    pub logs: crate::logs::LogHandles,
    /// The terminal service: PTY sessions, their owners and the stream hub.
    pub terminals: Arc<crate::terminals::TerminalService>,
    /// Workspace search: the content stream table and the path index of each project root.
    pub search: crate::search::SearchState,
    /// The browser service. `None` when Chromium is missing; the browser routes then answer 503 `browser_unavailable`.
    pub browser: Option<Arc<BrowserService>>,
    /// Forge integrations: the secret store of the forge tokens and the validated forge addresses.
    pub forge: crate::forge::ForgeState,
    /// The list-price table of the usage costs, loaded once at startup; `None` when the embedded file does not load.
    pub prices: Option<Arc<dirigent_history::prices::PriceTable>>,
    /// Web Push: the notifier, or `None` when the subscription store or the VAPID key did not open at start-up.
    pub notifier: Option<Arc<dirigent_sched::notify::Notifier>>,
    /// The automation scheduler, or `None` when its database did not open. Stopped and started by the binary.
    pub sched: Option<Arc<Scheduler>>,
    /// Per-agent capability snapshots (P4 PB16): a probe where the agent lists its capabilities, empty otherwise.
    pub capabilities: Arc<CapabilityRegistry>,
    /// The agent drivers the read path of `GET schedules` asks for their scheduled jobs.
    pub agents: Vec<Arc<dyn AgentDriver>>,
    /// The orchestration services (halt, delegations, tasks), or `None` when the saved halt could not be read; the
    /// orchestration routes then answer 503.
    pub orch: Option<Arc<crate::orch_state::OrchState>>,
    /// The computer-use service: the sandbox gate and the virtual desktop. Stopped by the binary.
    pub desktop: Arc<dirigent_desktop::Supervisor>,
    /// The realtime companion relay: provider connector, clock and the one-relay-per-session slots (P5 PFM5).
    pub realtime: crate::realtime::RealtimeRuntime,
    /// Workspace checkpoints: snapshots before mutating turns, with rollback.
    pub checkpoints: Arc<crate::checkpoints::CheckpointService>,
}

impl AppState {
    /// A weak reference to the parts; upgrading it returns `None` once every handle is dropped.
    #[must_use]
    pub fn downgrade(&self) -> Weak<AppParts> {
        Arc::downgrade(&self.inner)
    }

    /// Wraps parts that a hook upgraded from the session manager's weak reference.
    pub(crate) fn from_parts(inner: Arc<AppParts>) -> Self {
        Self { inner }
    }

    /// Assembles the state from its parts. Session-facing drivers are given once, here.
    #[must_use]
    pub fn new(config: ServerConfig, store: Store, agents: Vec<Arc<dyn AgentDriver>>) -> Self {
        Self::new_with_hooks(config, store, agents, Vec::new())
    }

    /// Like [`AppState::new`], with a browser service in place of the default (none). A test seam: tests pass a
    /// service connected to the fake `DevTools` endpoint; the binary passes `None` until Chromium is started.
    #[must_use]
    pub fn new_with_browser(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        browser: Option<Arc<BrowserService>>,
    ) -> Self {
        Self::assemble(
            config,
            store,
            agents,
            Vec::new(),
            (None, LogHandles::default(), browser),
            CapabilityRegistry::default(),
        )
    }

    /// Like [`AppState::new_with_capabilities`], with the test seams of [`Seams`].
    #[must_use]
    pub fn new_with_seams(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        capabilities: CapabilityRegistry,
        seams: Seams,
    ) -> Self {
        Self::assemble_with(
            config,
            store,
            agents,
            Vec::new(),
            (None, LogHandles::default(), None),
            capabilities,
            seams,
        )
    }

    /// Like [`AppState::new`], with the capability probes of the agents. A test seam: tests pass fixture sources; the
    /// binary passes the probes built from the configured agents through [`AppState::new_with_logs`].
    #[must_use]
    pub fn new_with_capabilities(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        capabilities: CapabilityRegistry,
    ) -> Self {
        Self::assemble(config, store, agents, Vec::new(), (None, LogHandles::default(), None), capabilities)
    }

    /// Like [`AppState::new`], with extra session hooks that run after the built-in ones. A test seam.
    #[must_use]
    pub fn new_with_hooks(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        extra_hooks: Vec<Arc<dyn SessionHook>>,
    ) -> Self {
        Self::assemble(
            config,
            store,
            agents,
            extra_hooks,
            (None, LogHandles::default(), None),
            CapabilityRegistry::default(),
        )
    }

    /// Like [`AppState::new_with_catalog`], with the log handles the tracing layer writes into. The binary passes the
    /// same handles to its layer, so the log routes read what the layer stored.
    #[must_use]
    pub fn new_with_logs(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        options: CatalogOptions,
        logs: LogHandles,
        capabilities: CapabilityRegistry,
    ) -> Self {
        Self::assemble(config, store, agents, Vec::new(), (Some(options), logs, None), capabilities)
    }

    /// Like [`AppState::new`], with the agent catalog: its built-in, file and stored agents join `agents` (drivers
    /// configured one by one win over a catalog entry with the same id).
    #[must_use]
    pub fn new_with_catalog(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        options: CatalogOptions,
    ) -> Self {
        Self::assemble(
            config,
            store,
            agents,
            Vec::new(),
            (Some(options), LogHandles::default(), None),
            CapabilityRegistry::default(),
        )
    }

    fn assemble(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        extra_hooks: Vec<Arc<dyn SessionHook>>,
        wiring: (Option<CatalogOptions>, LogHandles, Option<Arc<BrowserService>>),
        capabilities: CapabilityRegistry,
    ) -> Self {
        Self::assemble_with(config, store, agents, extra_hooks, wiring, capabilities, Seams::default())
    }

    fn assemble_with(
        config: ServerConfig,
        store: Store,
        agents: Vec<Arc<dyn AgentDriver>>,
        extra_hooks: Vec<Arc<dyn SessionHook>>,
        wiring: (Option<CatalogOptions>, LogHandles, Option<Arc<BrowserService>>),
        capabilities: CapabilityRegistry,
        seams: Seams,
    ) -> Self {
        let (catalog_options, logs, browser) = wiring;
        // Sessions left busy by a previous process cannot continue; mark them failed before serving anything.
        // A failure here is logged, not fatal: the server still starts and the affected sessions stay visible.
        if let Err(err) = crate::startup::recover_sessions(&store, &reattachable_agents(&agents)) {
            tracing::error!(error = %err, "could not recover sessions after restart");
        }
        let files = crate::files::FilesState::from_store(&store);
        let store = Arc::new(store);
        let hub = Arc::new(EventHub::new());
        // The layer's hub slot is filled here, where the hub is created. A second fill (another state in the same
        // process) is ignored: the first hub keeps the slot.
        let _ = logs.hub.set(Arc::clone(&hub));
        let settings = Arc::new(SettingsService::new(Arc::clone(&store), Arc::clone(&hub)));
        let terminals = crate::terminals::TerminalService::new(Arc::clone(&hub));
        let scripts =
            Arc::new(ScriptRunner::new(Arc::clone(&store), Arc::clone(&hub), Arc::clone(&terminals)));
        let history = HistoryHandle::spawn(&config, Arc::clone(&hub));
        let mut hooks = all_hooks();
        hooks.extend(extra_hooks);
        let default_cwd = config.default_cwd.clone();
        let engines = catalog_options.as_ref().and_then(|options| options.engines.clone());
        let catalog = catalog_options.map(|options| {
            CatalogService::with_options(&config, Arc::clone(&store), Arc::clone(&hub), options)
        });
        let sandbox = catalog.as_ref().map(|_| {
            Arc::new(crate::catalog::SandboxHub::new(
                Arc::clone(&settings),
                engines.unwrap_or_else(|| Arc::new(crate::catalog::sandbox::DefaultEngines)),
                config.data_dir.clone(),
                crate::catalog::sandbox::instance_id(&config.data_dir),
                config.sandbox_default,
            ))
        });
        let sched = crate::schedules_api::open_scheduler(&config, agents.clone(), seams.clock);
        let read_agents = agents.clone();
        let directory: Arc<dyn AgentDirectory> = match (&catalog, &sandbox) {
            (Some(service), Some(sandbox)) => {
                Arc::new(CatalogDirectory::new(agents, Arc::clone(service)).with_sandbox(Arc::clone(sandbox)))
            }
            _ => Arc::new(FixedDirectory::new(agents)),
        };
        let sessions = Arc::new(SessionManager::new(
            directory,
            Arc::clone(&store),
            Arc::clone(&hub),
            default_cwd,
            hooks,
        ));
        let exports_root = config.data_dir.join("exports");
        let export_ttl = config.export_token_ttl;
        let git =
            crate::git::GitService::new(dirigent_git::GitRunner::new(config.git.clone()), Arc::clone(&hub));
        let forge = crate::forge::ForgeState::open(&config.data_dir);
        let notifier = match crate::push_routes::open_notifier(
            &config.data_dir,
            &config.database_path(),
            seams.push_sender,
            seams.resolver.unwrap_or_else(|| Arc::new(dirigent_sched::notify::SystemResolver)),
        ) {
            Ok(notifier) => Some(notifier),
            Err(error) => {
                tracing::error!(error = %error, "push notifier could not open; push is disabled");
                None
            }
        };
        let orch = crate::orch_state::OrchState::build(
            &config,
            &store,
            git.runner(),
            &settings,
            sandbox.clone(),
            &read_agents,
            seams.orch,
        );
        let desktop = crate::routes::desktop::build(seams.desktop, &hub);
        let checkpoints = Arc::new(crate::checkpoints::CheckpointService::new(&config.data_dir));
        let parts = Arc::new(AppParts {
            config: Arc::new(config),
            store,
            hub,
            sessions: Arc::clone(&sessions),
            pair_limiter: Arc::new(PairLimiter::default()),
            share_limiter: Arc::new(ShareLimiter::default()),
            settings,
            scripts,
            history,
            exports: Arc::new(crate::exports::ExportStore::with_ttl(exports_root, export_ttl)),
            catalog,
            sandbox,
            git,
            files,
            logs,
            terminals,
            search: crate::search::SearchState::default(),
            browser,
            forge,
            prices: crate::usage_map::load_prices().map(Arc::new),
            notifier,
            sched,
            capabilities: Arc::new(capabilities),
            agents: read_agents,
            orch,
            desktop,
            realtime: crate::realtime::RealtimeRuntime::default(),
            checkpoints,
        });
        if let Some(orch) = &parts.orch {
            orch.attach(&parts);
        }
        // The session manager keeps only a weak reference to the parts, so no cycle forms.
        sessions.attach_state(Arc::downgrade(&parts));
        Self { inner: parts }
    }
}

/// The ids of the agents whose sessions can re-attach after a restart: the drivers that report `AgentBound` and
/// support resuming. Their busy and idle sessions are left for the start-up re-attach to settle.
#[must_use]
pub fn reattachable_agents(agents: &[Arc<dyn AgentDriver>]) -> Vec<AgentId> {
    agents
        .iter()
        .filter(|driver| driver.info().protocol == AgentProtocol::Prime)
        .map(|driver| driver.info().id.clone())
        .collect()
}

/// Builds the HTTP router. Every `/api/v1` route except pairing goes through [`require_session`].
pub fn build_app(state: AppState) -> Router {
    crate::attachments::spawn_background(&state);
    crate::agent_events::spawn(&state);
    crate::resume::spawn_startup(&state);
    crate::catalog::spawn_startup(&state);
    crate::forge::spawn_startup(&state);
    crate::orch_state::spawn_forwarders(&state);
    crate::exports::spawn_sweeper(std::sync::Arc::clone(&state.exports));
    let guarded = Router::new()
        .route(routes::LOGOUT, post(crate::api::logout))
        .route(routes::BOOTSTRAP, post(crate::api::bootstrap))
        .route(routes::LIST_AGENTS, post(crate::api::list_agents))
        .route(routes::LIST_SESSIONS, post(crate::api::list_sessions))
        .route(routes::CREATE_SESSION, post(crate::api::create_session))
        .route(routes::GET_TRANSCRIPT, post(crate::api::get_transcript))
        .route(routes::PROMPT, post(crate::api::prompt))
        .route(routes::CANCEL, post(crate::api::cancel))
        .route(routes::ANSWER_PERMISSION, post(crate::api::answer_permission))
        .route(routes::RENAME_SESSION, post(crate::api::rename_session))
        .route(routes::CLOSE_SESSION, post(crate::api::close_session))
        .route(routes::HIGHLIGHT, post(crate::highlight::handle))
        .route(routes::EVENTS, get(crate::ws::upgrade))
        .merge(crate::activity::router())
        .merge(crate::export_routes::router())
        .merge(crate::admin::router())
        .merge(crate::attachments::router())
        .merge(crate::catalog::router())
        .merge(crate::checkpoints::router())
        .merge(crate::assistants::router())
        .merge(crate::cli_routes::router())
        .merge(crate::files::router())
        .merge(crate::files::office::router())
        .merge(crate::forge::router())
        .merge(crate::fork::router())
        .merge(crate::git::router())
        .merge(crate::history::router())
        .merge(crate::import_routes::router())
        .merge(crate::lifecycle::router())
        .merge(crate::logs::routes::router())
        .merge(crate::orch_routes::router(&state))
        .merge(crate::passthrough::router())
        .merge(crate::personal_api::router())
        .merge(crate::push_routes::router())
        .merge(crate::projects::router())
        .merge(crate::quick_message_routes::router())
        .merge(crate::queue::router())
        .merge(crate::resume::router())
        .merge(crate::routes::router())
        .merge(crate::schedules_api::router())
        .merge(crate::scripts::router())
        .merge(crate::search::router())
        .merge(crate::settings::router())
        .merge(crate::share_routes::router())
        .merge(crate::tag_routes::router())
        .merge(crate::terminals::router())
        .merge(crate::titles::router())
        .merge(crate::usage::router())
        .merge(crate::usage_routes::router())
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), require_session));

    // Anything that is not an API route is the embedded browser UI (with SPA fallback for client-side routes).
    let router = Router::new()
        .route(routes::HEALTH, get(|| async { "ok" }))
        .route(routes::PAIR, post(crate::api::pair))
        .merge(crate::share_routes::public_router())
        .merge(guarded)
        .fallback(crate::assets::serve_ui)
        .with_state(state);
    crate::security::apply(router)
}
