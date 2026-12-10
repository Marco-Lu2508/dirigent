//! The orchestration services of the server (CO7): the global halt, the delegation service and the task service, built
//! once at start-up over the real session spawner, and the forwarders that publish their events to the hub.
//!
//! Wiring facts:
//! - The services are generic over their spawner and clock; they get [`SharedSpawner`] and [`SharedClock`], thin
//!   wrappers over `Arc<dyn ..>`, so a test replaces the spawner, the clock, the merge port and the sandbox answer
//!   through [`OrchSeams`] without touching the types.
//! - The real spawner needs the finished state; [`OrchState::attach`] hands it a weak link after the state exists.
//! - `with_pickup` is not used: the task pickup stays off.
//! - Forwarders start in [`spawn_forwarders`] (called by `build_app`, which runs inside the runtime) and end in
//!   [`OrchState::stop`], which the binary awaits after the listener has stopped.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use dirigent_drivers::AgentDriver;
use dirigent_drivers::ask::{Clock, SystemClock};
use dirigent_git::GitRunner;
use dirigent_sched::delegation::{DelegationService, HaltCheck};
use dirigent_sched::halt::Halt;
use dirigent_sched::spawn::SessionSpawner;
use dirigent_sched::tasks::{LedgerMeter, MergePort, RealGit, TaskConfig, TaskService};
use dirigent_store::Store;
use dirigent_types::{AgentId, AgentRef, GlobalEvent, OrchEvent};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use crate::app::{AppParts, AppState};
use crate::catalog::SandboxHub;
use crate::config::ServerConfig;
use crate::hub::EventHub;
use crate::orch_idem::Idem;
use crate::orch_spawner::ServerSpawner;
use crate::orch_wiring::{HubProbe, HubSink, Link, MemorySink, SettingsMerge, SharedClock, SharedSpawner};
use crate::settings::SettingsService;

/// Settings key that names the agent that runs tasks. Without it the first available configured agent runs them.
pub const TASK_AGENT_SETTING: &str = "orch.task_agent";

/// Test seams of the orchestration wiring. `Default` is what the binary uses.
#[derive(Default)]
pub struct OrchSeams {
    /// Clock of the services and of the idempotency keys; `None` is the system clock.
    pub clock: Option<Arc<dyn Clock>>,
    /// Replaces the session spawner (a fake that records its calls).
    pub spawner: Option<Arc<dyn SessionSpawner>>,
    /// Replaces the git merge of `approve`.
    pub merge: Option<Arc<dyn MergePort>>,
    /// A fixed answer to "is a container engine available".
    pub engine: Option<bool>,
}

/// The halt as the server holds it.
pub type ServerHalt = Halt<SharedSpawner, SharedClock>;
/// The delegation service as the server holds it.
pub type ServerDelegations = DelegationService<SharedSpawner, SharedClock>;
/// The task service as the server holds it.
pub type ServerTasks = TaskService<RealGit, SharedSpawner, SharedClock>;

/// Everything the orchestration routes use.
pub struct OrchState {
    /// The global kill switch.
    pub halt: Arc<ServerHalt>,
    /// Delegations of agent sessions.
    pub delegations: ServerDelegations,
    /// Tasks of the board.
    pub tasks: ServerTasks,
    /// Idempotency keys and the request budget.
    pub idem: Arc<Idem>,
    link: Link,
    server_spawner: Option<Arc<ServerSpawner>>,
    forwarders: Mutex<Option<Vec<JoinHandle<()>>>>,
}

/// The agent that runs tasks: the setting, else the first available driver, else the first driver.
fn task_agent(store: &Store, agents: &[Arc<dyn AgentDriver>]) -> AgentRef {
    let named = store.get_setting(TASK_AGENT_SETTING).ok().flatten();
    let named = named.as_ref().and_then(|value| value.as_str()).map(str::to_owned);
    let id = named.or_else(|| {
        let pick = agents.iter().find(|driver| driver.info().available).or_else(|| agents.first());
        pick.map(|driver| driver.info().id.as_str().to_owned())
    });
    AgentRef { agent: AgentId::new(id.unwrap_or_else(|| "none".to_owned())), profile: None }
}

impl OrchState {
    /// Builds the services. `None` (logged) when the saved halt cannot be read: the server then runs without
    /// orchestration and the routes answer `503`.
    #[must_use]
    pub fn build(
        config: &ServerConfig,
        store: &Arc<Store>,
        runner: &Arc<GitRunner>,
        settings: &Arc<SettingsService>,
        sandbox: Option<Arc<SandboxHub>>,
        agents: &[Arc<dyn AgentDriver>],
        seams: OrchSeams,
    ) -> Option<Arc<Self>> {
        let clock: Arc<dyn Clock> = seams.clock.unwrap_or_else(|| Arc::new(SystemClock));
        let server_spawner = seams.spawner.is_none().then(ServerSpawner::new);
        let spawner: Arc<dyn SessionSpawner> = match (seams.spawner, &server_spawner) {
            (Some(fake), _) => fake,
            (None, Some(real)) => Arc::clone(real) as Arc<dyn SessionSpawner>,
            (None, None) => return None,
        };
        let (spawner, wall) = (SharedSpawner(spawner), SharedClock(Arc::clone(&clock)));
        let halt = match Halt::load(Arc::clone(store), spawner.clone(), wall.clone()) {
            Ok(halt) => Arc::new(halt),
            Err(error) => {
                tracing::error!(%error, "the saved halt could not be read; orchestration is disabled");
                return None;
            }
        };
        let check: Arc<dyn HaltCheck> = Arc::clone(&halt) as Arc<dyn HaltCheck>;
        let link: Link = Arc::new(OnceLock::new());
        let sink = Arc::new(HubSink { link: Arc::clone(&link) });
        let delegations = DelegationService::with_depth(
            Arc::clone(store),
            spawner.clone(),
            Arc::clone(&check),
            sink,
            wall.clone(),
            config.delegation_depth,
        );
        let home = std::path::absolute(&config.data_dir).unwrap_or_else(|_| config.data_dir.clone());
        let task_config = TaskConfig { home, agent: task_agent(store, agents) };
        let meter = Arc::new(LedgerMeter::new(dirigent_drivers::sandbox::SystemClock, MemorySink::default()));
        let probe = Arc::new(HubProbe { hub: sandbox, fixed: seams.engine });
        let merge: Arc<dyn MergePort> = seams.merge.unwrap_or_else(|| {
            Arc::new(SettingsMerge { runner: Arc::clone(runner), settings: Arc::clone(settings) })
        });
        let tasks = TaskService::new(
            Arc::clone(store),
            RealGit::new(Arc::clone(runner)),
            spawner,
            wall,
            check,
            meter,
            probe,
            task_config,
        )
        .with_merge_port(merge);
        match tasks.reconcile() {
            Ok(repairs) if !repairs.is_empty() => {
                tracing::warn!(
                    runs = repairs.len(),
                    "task runs left open by the last process were marked interrupted"
                );
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "reconciling the task runs failed"),
        }
        Some(Arc::new(Self {
            halt,
            delegations,
            tasks,
            idem: Idem::new(clock),
            link,
            server_spawner,
            forwarders: Mutex::new(None),
        }))
    }

    /// Gives the services the state they create sessions in. Called once, right after the state exists.
    pub(crate) fn attach(&self, parts: &Arc<AppParts>) {
        let weak: Weak<AppParts> = Arc::downgrade(parts);
        let _ = self.link.set(weak.clone());
        if let Some(spawner) = &self.server_spawner {
            let halt: Arc<dyn HaltCheck> = Arc::clone(&self.halt) as Arc<dyn HaltCheck>;
            spawner.attach(weak, Arc::downgrade(&halt));
        }
    }

    /// Ends the forwarders and waits for them. The services end with their last owner: the delegation forwarders and
    /// the run watchers are aborted when the services are dropped.
    pub async fn stop(&self) {
        let handles = self.forwarders.lock().unwrap_or_else(PoisonError::into_inner).take();
        for handle in handles.unwrap_or_default() {
            handle.abort();
            let _ = handle.await;
        }
    }

    /// How many event forwarders run (tests).
    #[must_use]
    pub fn live_forwarders(&self) -> usize {
        let held = self.forwarders.lock().unwrap_or_else(PoisonError::into_inner);
        held.as_ref().map_or(0, |handles| handles.iter().filter(|h| !h.is_finished()).count())
    }
}

/// Starts the two forwarders (halt events and task events to the hub), once per state.
pub(crate) fn spawn_forwarders(state: &AppState) {
    let Some(orch) = &state.orch else { return };
    let mut held = orch.forwarders.lock().unwrap_or_else(PoisonError::into_inner);
    if held.is_some() {
        return;
    }
    let halt = forward(orch.halt.subscribe(), Arc::clone(&state.hub));
    let tasks = forward(orch.tasks.subscribe(), Arc::clone(&state.hub));
    *held = Some(vec![halt, tasks]);
}

/// Publishes every event of `rx` as `GlobalEvent::Orch`.
fn forward(mut rx: broadcast::Receiver<OrchEvent>, hub: Arc<EventHub>) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    hub.publish_global(GlobalEvent::Orch(event));
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "orchestration events were dropped for a slow forwarder");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}
