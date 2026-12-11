//! The scheduler facade the server holds: the automation store, the clock and the runner's start and stop.
//!
//! [`Scheduler::start`] spawns the runner loop once. [`Scheduler::stop`] signals it and awaits the task, so the loop
//! never outlives a stopped facade. CRUD calls and the preview take their `now` from the injected [`WallClock`].
//! Note: the runner loop and [`Scheduler::run_now`] read the system clock themselves (see the runner module).

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use dirigent_drivers::AgentDriver;
use dirigent_types::{Automation, AutomationDraft};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::SchedError;
use crate::cron;
use crate::crud::AutomationPage;
use crate::delegation::HaltCheck;
use crate::history::{Page, Run, list_runs};
use crate::runner;
use crate::source::PickupTick;
use crate::store::AutomationStore;

/// The source of "now" for the facade. Tests inject a manual clock.
pub trait WallClock: Send + Sync + 'static {
    /// The current instant, UTC.
    fn now(&self) -> DateTime<Utc>;
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// The running loop: the signal that stops it and the task to await.
struct Running {
    stop: oneshot::Sender<()>,
    handle: JoinHandle<()>,
}

/// Owns the automation store, the clock and the runner loop of one database file.
pub struct Scheduler {
    store: AutomationStore,
    clock: Arc<dyn WallClock>,
    drivers: Vec<Arc<dyn AgentDriver>>,
    owner: String,
    lease: Duration,
    pickup: Option<Arc<dyn PickupTick>>,
    halt: Mutex<Option<Arc<dyn HaltCheck>>>,
    running: Mutex<Option<Running>>,
}

impl Scheduler {
    /// Opens the database at `db_path` (migrations applied) and builds a stopped facade.
    ///
    /// `owner` names this process in the run leases, `lease` is how long a run may run before it counts as
    /// interrupted (and the hard timeout of one fire), and `drivers` are the agent drivers a fire picks its
    /// agent from (see [`runner`] on the binding). Opening the store reconciles runs a previous process left
    /// `running` to `interrupted`.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be opened or migrated.
    pub fn new(
        db_path: &Path,
        clock: Arc<dyn WallClock>,
        drivers: Vec<Arc<dyn AgentDriver>>,
        owner: impl Into<String>,
        lease: Duration,
    ) -> Result<Self, SchedError> {
        Ok(Self {
            store: AutomationStore::open(db_path)?,
            clock,
            drivers,
            owner: owner.into(),
            lease,
            pickup: None,
            halt: Mutex::new(None),
            running: Mutex::new(None),
        })
    }

    /// Sets the task pickup that every tick of the runner loop runs (CO9). Call it before [`Scheduler::start`].
    #[must_use]
    pub fn with_pickup(mut self, pickup: Arc<dyn PickupTick>) -> Self {
        self.pickup = Some(pickup);
        self
    }

    /// Wires the global halt into every tick and `run_now`: while it is engaged, automations do not fire and a
    /// fire in progress cancels its session. The server calls this once its halt exists (the halt is built after
    /// the scheduler in the server's assembly order, hence a setter besides the builder form).
    pub fn set_halt_check(&self, halt: Arc<dyn HaltCheck>) {
        *self.halt.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(halt);
    }

    /// Builder form of [`Scheduler::set_halt_check`].
    #[must_use]
    pub fn with_halt_check(self, halt: Arc<dyn HaltCheck>) -> Self {
        self.set_halt_check(halt);
        self
    }

    /// Creates an automation. See [`AutomationStore::create`].
    ///
    /// # Errors
    ///
    /// The errors of [`AutomationStore::create`].
    pub async fn create(&self, draft: AutomationDraft) -> Result<Automation, SchedError> {
        self.store.create(draft, self.clock.now()).await
    }

    /// Lists automations. See [`AutomationStore::list`].
    ///
    /// # Errors
    ///
    /// The errors of [`AutomationStore::list`].
    pub async fn list(&self, cursor: Option<String>, limit: usize) -> Result<AutomationPage, SchedError> {
        self.store.list(cursor, limit).await
    }

    /// Reads one automation. See [`AutomationStore::get`].
    ///
    /// # Errors
    ///
    /// The errors of [`AutomationStore::get`].
    pub async fn get(&self, id: &str) -> Result<Automation, SchedError> {
        self.store.get(id).await
    }

    /// Replaces an automation. See [`AutomationStore::update`].
    ///
    /// # Errors
    ///
    /// The errors of [`AutomationStore::update`].
    pub async fn update(&self, draft: AutomationDraft) -> Result<Automation, SchedError> {
        self.store.update(draft, self.clock.now()).await
    }

    /// Removes an automation. See [`AutomationStore::delete`].
    ///
    /// # Errors
    ///
    /// The errors of [`AutomationStore::delete`].
    pub async fn delete(&self, id: &str) -> Result<(), SchedError> {
        self.store.delete(id).await
    }

    /// Pauses or resumes an automation. See [`AutomationStore::set_paused`].
    ///
    /// # Errors
    ///
    /// The errors of [`AutomationStore::set_paused`].
    pub async fn set_paused(&self, id: &str, paused: bool) -> Result<Automation, SchedError> {
        self.store.set_paused(id, paused, self.clock.now()).await
    }

    /// The next `count` instants of a cron expression after the clock's now. See [`cron::preview`].
    ///
    /// # Errors
    ///
    /// The errors of [`cron::preview`].
    pub fn preview(&self, expr: &str, zone: &str, count: usize) -> Result<Vec<DateTime<Utc>>, SchedError> {
        cron::preview(expr, zone, self.clock.now(), count)
    }

    /// Spawns the runner loop. Calling it while the loop runs does nothing.
    pub fn start(&self) {
        let mut guard = self.lock();
        if guard.is_some() {
            return;
        }
        let (stop, stop_rx) = oneshot::channel();
        let runner = self.runner();
        let handle = tokio::spawn(async move {
            runner
                .run_loop(async {
                    let _ = stop_rx.await;
                })
                .await;
        });
        *guard = Some(Running { stop, handle });
    }

    /// Signals the runner loop to stop and awaits its task. Does nothing when the loop is not running.
    pub async fn stop(&self) {
        let running = self.lock().take();
        if let Some(Running { stop, handle }) = running {
            let _ = stop.send(());
            let _ = handle.await;
        }
    }

    /// Runs one tick of the runner at the injected clock's now: sweeps interrupted runs and fires every due
    /// automation. The fires continue in their own tasks, which the report lists. Tests drive fires through this
    /// with a manual clock; the runner loop calls the same tick.
    pub async fn tick(&self) -> runner::TickReport {
        self.runner().tick(self.clock.now()).await
    }

    /// Runs an automation once now, whether or not it is enabled. See [`runner::Scheduler::run_now`].
    ///
    /// # Errors
    ///
    /// [`SchedError::NotFound`] if no automation has the id; store errors otherwise.
    pub async fn run_now(&self, id: &str) -> Result<String, SchedError> {
        self.runner().run_now(id).await
    }

    /// One page of the run history of an automation, newest fire first (see [`crate::history::list_runs`]).
    ///
    /// # Errors
    ///
    /// [`SchedError::NotFound`] if no automation has the id; [`SchedError::InvalidAutomation`] for a page size out of
    /// range; store errors otherwise.
    pub async fn runs(&self, id: &str, cursor: Option<i64>, limit: usize) -> Result<Page<Run>, SchedError> {
        self.store.get(id).await?;
        let store = self.store.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || list_runs(&store, &id, cursor, limit)).await.map_err(|err| {
            SchedError::Store(dirigent_store::StoreError::Rejected(format!("background task failed: {err}")))
        })?
    }

    fn runner(&self) -> runner::Scheduler {
        let runner =
            runner::Scheduler::new(self.store.clone(), self.drivers.clone(), self.owner.clone(), self.lease);
        let runner = match &self.pickup {
            Some(pickup) => runner.with_pickup(Arc::clone(pickup)),
            None => runner,
        };
        match self.halt.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
            Some(halt) => runner.with_halt_check(Arc::clone(halt)),
            None => runner,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Running>> {
        match self.running.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}
