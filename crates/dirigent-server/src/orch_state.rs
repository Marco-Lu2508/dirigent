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
use dirigent_sched::tasks::{LedgerMeter, MergePort, RealGit, RunRepair, TaskConfig, TaskService};
use dirigent_store::Store;
use dirigent_types::{AgentId, AgentRef, GlobalEvent, OrchEvent, SessionId};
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
    /// The spawner the services run on; retained so start-up can stop the sessions of reconciled rows.
    spawner: Arc<dyn SessionSpawner>,
    /// Sessions of runs/delegations reconciled at build whose rows are already ended; their stops run in
    /// [`spawn_forwarders`] (the build itself is synchronous and cannot await the spawner).
    reconcile_stops: Mutex<Vec<SessionId>>,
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
        let service_spawner: Arc<dyn SessionSpawner> = Arc::clone(&spawner);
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
            spawner.clone(),
            wall,
            check,
            meter,
            probe,
            task_config,
        )
        .with_merge_port(merge);
        // Restart reconciliation, rows first (synchronous, before anything is served): task runs a dead
        // process left open are marked interrupted, delegation rows likewise. The sessions those rows
        // recorded may have been reattached since; their stops are deferred to `spawn_forwarders`, which
        // runs inside the runtime before the scheduler starts its first tick.
        let mut reconcile_stops: Vec<SessionId> = Vec::new();
        match tasks.reconcile() {
            Ok(repairs) => {
                if !repairs.is_empty() {
                    tracing::warn!(
                        runs = repairs.len(),
                        "task runs left open by the last process were marked interrupted"
                    );
                }
                reconcile_stops.extend(repairs.iter().filter_map(|repair| match repair {
                    RunRepair::MarkedInterrupted { session: Some(session), .. } => Some(session.clone()),
                    _ => None,
                }));
            }
            Err(error) => tracing::warn!(%error, "reconciling the task runs failed"),
        }
        match delegations.reconcile_rows() {
            Ok(rows) => {
                if !rows.is_empty() {
                    tracing::warn!(
                        delegations = rows.len(),
                        "delegations left open by the last process were marked interrupted"
                    );
                }
                reconcile_stops.extend(rows.iter().filter_map(|row| row.child.clone()));
            }
            Err(error) => tracing::warn!(%error, "reconciling the delegations failed"),
        }
        Some(Arc::new(Self {
            halt,
            delegations,
            tasks,
            idem: Idem::new(clock),
            spawner: service_spawner,
            reconcile_stops: Mutex::new(reconcile_stops),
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
        // The automation scheduler fires nothing while this halt is engaged (its tick checks before every
        // claim, and a running fire cancels its session when the halt engages).
        if let Some(sched) = &parts.sched {
            let halt: Arc<dyn HaltCheck> = Arc::clone(&self.halt) as Arc<dyn HaltCheck>;
            sched.set_halt_check(halt);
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

/// Starts the two forwarders (halt events and task events to the hub), once per state. Also stops the
/// sessions of the runs and delegations reconciled at build: their rows already say `interrupted`, and a
/// session reattached since must not keep working unsupervised.
pub(crate) fn spawn_forwarders(state: &AppState) {
    let Some(orch) = &state.orch else { return };
    let mut held = orch.forwarders.lock().unwrap_or_else(PoisonError::into_inner);
    if held.is_some() {
        return;
    }
    let halt = forward(orch.halt.subscribe(), Arc::clone(&state.hub));
    let tasks = forward(orch.tasks.subscribe(), Arc::clone(&state.hub));
    let mut handles = vec![halt, tasks];
    let stops = std::mem::take(&mut *orch.reconcile_stops.lock().unwrap_or_else(PoisonError::into_inner));
    if !stops.is_empty() {
        let spawner = Arc::clone(&orch.spawner);
        handles.push(tokio::spawn(async move {
            for session in stops {
                if let Err(error) =
                    spawner.stop(session.clone(), dirigent_sched::spawn::StopReason::Halt).await
                {
                    tracing::warn!(
                        session = session.as_str(),
                        code = error.code(),
                        "stopping a reconciled session failed"
                    );
                }
            }
        }));
    }
    *held = Some(handles);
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
