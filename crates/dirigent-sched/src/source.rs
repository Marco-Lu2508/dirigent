//! The task source seam (CO9): manual tasks now, forge sources in P4. A [`TaskSource`] hands out drafts; the
//! [`TaskPickup`] driver, called on the scheduler tick, creates them through `TaskService::create`.
//!
//! Rules:
//! - Auto-pickup is OFF unless the project has opted in ([`PickupPolicy::OptIn`], kept in the settings table under
//!   `task_pickup:<project id>`; the table needed no change). An unreadable or unknown value counts as off. The source
//!   is not called at all for a project that is off.
//! - A draft that names another project than the one that opted in is dropped, so a source cannot create tasks in a
//!   project that did not ask for it.
//! - Drafts are created as the opted-in user and stay in `draft`: nothing here runs or approves a task.
//! - The watermark of a source and project is kept in the settings table and moves only after the drafts were
//!   handled without a store failure (at-least-once: a failed tick repeats the same range).

use std::sync::Arc;

use dirigent_drivers::ask::Clock;
use dirigent_store::Store;
use dirigent_types::{Actor, ProjectId, TaskDraft, TaskId, UserId};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::error::OrchError;
use crate::spawn::SessionSpawner;
use crate::tasks::{GitPort, TaskService};

/// Where a source stopped reading: an opaque number the source defines (a cursor, a timestamp, an event id).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Watermark(pub u64);

/// Why a source gave no drafts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SourceError {
    /// The source cannot be reached now; the next tick tries again.
    #[error("the task source is unavailable")]
    Unavailable,
    /// The source refused the request (for example its credentials); trying again does not help.
    #[error("the task source rejected the request")]
    Rejected,
}

/// Something that makes task drafts: a forge, a mail box, the manual form.
pub trait TaskSource: Send + Sync + 'static {
    /// A short stable name; part of the key of the stored watermark.
    fn name(&self) -> &'static str;

    /// The drafts that appeared after `since`. May block (it runs on a blocking thread).
    ///
    /// # Errors
    ///
    /// [`SourceError`] when the source cannot answer.
    fn pickup(&self, since: Watermark) -> Result<Vec<TaskDraft>, SourceError>;

    /// The watermark to store once the drafts of `pickup(since)` were handled. The default keeps `since`.
    fn watermark_after(&self, since: Watermark) -> Watermark {
        since
    }
}

/// The source of tasks the user types in: it never has anything to pick up.
#[derive(Debug, Clone, Copy, Default)]
pub struct ManualSource;

impl TaskSource for ManualSource {
    fn name(&self) -> &'static str {
        "manual"
    }

    fn pickup(&self, _since: Watermark) -> Result<Vec<TaskDraft>, SourceError> {
        Ok(Vec::new())
    }
}

/// Whether a project lets a source create tasks by itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickupPolicy {
    /// No pickup (the default).
    #[default]
    Off,
    /// The user opted in: sources may create draft tasks in this project.
    OptIn,
}

fn policy_key(project: &ProjectId) -> String {
    format!("task_pickup:{}", project.as_str())
}

fn watermark_key(source: &str, project: &ProjectId) -> String {
    format!("task_pickup_mark:{source}:{}", project.as_str())
}

impl PickupPolicy {
    /// The policy of `project`; anything unreadable is [`PickupPolicy::Off`].
    #[must_use]
    pub fn load(store: &Store, project: &ProjectId) -> Self {
        match store.get_setting(&policy_key(project)) {
            Ok(Some(value)) => serde_json::from_value(value).unwrap_or_default(),
            _ => Self::Off,
        }
    }

    /// Stores the policy of `project`.
    ///
    /// # Errors
    ///
    /// The store's error when the setting cannot be written.
    pub fn save(self, store: &Store, project: &ProjectId) -> Result<(), dirigent_store::StoreError> {
        store.set_setting(&policy_key(project), &json!(self))
    }
}

/// The watermark stored for `source` and `project`; absent or unreadable is zero.
#[must_use]
pub fn stored_watermark(store: &Store, source: &str, project: &ProjectId) -> Watermark {
    match store.get_setting(&watermark_key(source, project)) {
        Ok(Some(value)) => serde_json::from_value(value).unwrap_or_default(),
        _ => Watermark::default(),
    }
}

/// What one pickup tick did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PickupReport {
    /// Projects whose source was asked.
    pub asked: usize,
    /// The draft tasks that were created.
    pub created: Vec<TaskId>,
    /// Drafts that were dropped (other project, or refused by the create rules).
    pub skipped: usize,
    /// Failures as short texts; the tick carries on after them.
    pub errors: Vec<String>,
}

/// Creates the drafts of one source for every project that opted in. Call [`TaskPickup::tick`] from the scheduler tick.
pub struct TaskPickup<G: GitPort, S: SessionSpawner, C: Clock> {
    service: Arc<TaskService<G, S, C>>,
    store: Arc<Store>,
    source: Arc<dyn TaskSource>,
    user: UserId,
}

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskPickup<G, S, C> {
    /// A driver for `source`. `user` is the user who opted in; the created tasks are theirs.
    #[must_use]
    pub fn new(
        service: Arc<TaskService<G, S, C>>,
        store: Arc<Store>,
        source: Arc<dyn TaskSource>,
        user: UserId,
    ) -> Self {
        Self { service, store, source, user }
    }

    /// One pickup round. A project that is off is not asked.
    pub async fn tick(&self) -> PickupReport {
        let mut report = PickupReport::default();
        let projects = match self.store.list_projects() {
            Ok(projects) => projects,
            Err(error) => {
                report.errors.push(error.to_string());
                return report;
            }
        };
        for project in projects {
            if PickupPolicy::load(&self.store, &project.id) == PickupPolicy::OptIn {
                self.pick_for(&project.id, &mut report).await;
            }
        }
        report
    }

    async fn pick_for(&self, project: &ProjectId, report: &mut PickupReport) {
        let since = stored_watermark(&self.store, self.source.name(), project);
        report.asked += 1;
        let source = Arc::clone(&self.source);
        let drafts = match tokio::task::spawn_blocking(move || source.pickup(since)).await {
            Ok(Ok(drafts)) => drafts,
            Ok(Err(error)) => {
                report.errors.push(error.to_string());
                return;
            }
            Err(error) => {
                report.errors.push(error.to_string());
                return;
            }
        };
        let mut clean = true;
        for draft in drafts {
            if draft.project != *project {
                report.skipped += 1;
                continue;
            }
            match self.service.create(draft, Actor::User(self.user.clone())).await {
                Ok(id) => report.created.push(id),
                Err(OrchError::NotAllowed | OrchError::NotFound) => report.skipped += 1,
                Err(error) => {
                    clean = false;
                    report.errors.push(error.to_string());
                }
            }
        }
        if clean {
            let next = self.source.watermark_after(since);
            let key = watermark_key(self.source.name(), project);
            if let Err(error) = self.store.set_setting(&key, &json!(next)) {
                report.errors.push(error.to_string());
            }
        }
    }
}

/// What the automation scheduler calls on every tick (see `Scheduler::with_pickup`).
pub trait PickupTick: Send + Sync + 'static {
    /// One pickup round.
    fn tick(&self) -> BoxFuture<'_, PickupReport>;
}

impl<G: GitPort, S: SessionSpawner, C: Clock> PickupTick for TaskPickup<G, S, C> {
    fn tick(&self) -> BoxFuture<'_, PickupReport> {
        Box::pin(TaskPickup::tick(self))
    }
}
