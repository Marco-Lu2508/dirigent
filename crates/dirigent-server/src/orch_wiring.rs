//! Small adapters that let the generic orchestration services run on trait objects (CO7): a shared clock, a shared
//! spawner, the sandbox probe, the in-memory budget sink and the sink that publishes to the hub.
//!
//! The budget sink is in memory on purpose: a run does not survive a restart (`reconcile` marks it interrupted), so
//! its counts need not either.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use dirigent_drivers::ask::Clock;
use dirigent_git::GitError;
use dirigent_git::runner::GitRunner;
use dirigent_sched::budget::{RunKey, RunUsage, UsageSink};
use dirigent_sched::delegation::{DelegationOutcome, DelegationSink, DelegationSummary};
use dirigent_sched::spawn::{SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_sched::tasks::{GitMerge, MergeOutcome, MergePort, SandboxProbe};
use dirigent_types::{
    GlobalEvent, OrchEvent, QuestionId, QuestionResolution, SessionEventKind, SessionId, TranscriptItem,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

use crate::app::{AppParts, AppState};
use crate::catalog::SandboxHub;
use crate::settings::SettingsService;

/// A clock the services share: they take their clock by value, so the dyn clock is wrapped.
#[derive(Clone)]
pub struct SharedClock(pub Arc<dyn Clock>);

impl Clock for SharedClock {
    fn now_ms(&self) -> i64 {
        self.0.now_ms()
    }
}

/// A spawner the services share, for the same reason.
#[derive(Clone)]
pub struct SharedSpawner(pub Arc<dyn SessionSpawner>);

impl SessionSpawner for SharedSpawner {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        self.0.spawn(spec)
    }

    fn stop(&self, id: SessionId, reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        self.0.stop(id, reason)
    }

    fn subscribe(
        &self,
        id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        self.0.subscribe(id)
    }

    fn answer(
        &self,
        id: SessionId,
        request: QuestionId,
        resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        self.0.answer(id, request, resolution)
    }
}

/// Whether a container engine is there: the answer of the sandbox hub, or a fixed answer (a test seam).
pub struct HubProbe {
    /// The sandbox hub; `None` for an app built without a catalog.
    pub hub: Option<Arc<SandboxHub>>,
    /// A fixed answer that replaces the hub's.
    pub fixed: Option<bool>,
}

impl SandboxProbe for HubProbe {
    fn engine_available(&self) -> bool {
        self.fixed.unwrap_or_else(|| self.hub.as_ref().is_some_and(|hub| hub.runtime().is_ok()))
    }
}

/// The budget counts of the open runs, in memory.
#[derive(Default)]
pub struct MemorySink(Mutex<HashMap<RunKey, RunUsage>>);

impl UsageSink for MemorySink {
    fn load(&self, run: &RunKey) -> Option<RunUsage> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(run).copied()
    }

    fn save(&self, run: &RunKey, usage: RunUsage) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(run.clone(), usage);
    }
}

/// The weak link to the state, filled once the state exists.
pub type Link = Arc<OnceLock<Weak<AppParts>>>;

/// Publishes the progress of a delegation to the hub and writes its summary into the parent session.
pub struct HubSink {
    /// The state, as a weak link (the state owns the services that own this sink).
    pub link: Link,
}

impl HubSink {
    fn state(&self) -> Option<AppState> {
        self.link.get().and_then(Weak::upgrade).map(AppState::from_parts)
    }
}

impl DelegationSink for HubSink {
    fn progress(&self, _parent: &SessionId, event: OrchEvent) {
        if let Some(state) = self.state() {
            state.hub.publish_global(GlobalEvent::Orch(event));
        }
    }

    fn summary(&self, summary: DelegationSummary) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Some(state) = self.state() else { return };
            let outcome = match summary.outcome {
                DelegationOutcome::Done => "done",
                DelegationOutcome::Failed => "failed",
                DelegationOutcome::Stopped => "stopped",
                DelegationOutcome::BudgetExceeded => "budget exceeded",
            };
            let mut text =
                format!("Delegation to session {} ended: {outcome}, {} turns.", summary.child, summary.turns);
            if let Some(reason) = &summary.reason {
                let _ = write!(text, " Reason: {reason}");
            }
            if let Some(last) = &summary.last_message_excerpt {
                let _ = write!(text, " Last message: {last}");
            }
            let item = TranscriptItem::AgentNote { kind: "delegation_summary".to_owned(), text };
            let kinds = vec![SessionEventKind::ItemAdded(item)];
            if let Err(error) = state.sessions.emit(&summary.parent, kinds).await {
                tracing::warn!(parent = %summary.parent, code = ?error.0.code, "writing the delegation summary failed");
            }
        })
    }
}

/// The merge of `approve` with the git identity of the settings. The runner of the server never reads the user's own
/// git configuration, so without this identity a merge commit is refused ("Set your name and e-mail in Settings > Git").
/// The identity is read at every merge: a change in the settings applies at once.
pub struct SettingsMerge {
    /// The runner every git call of the server goes through.
    pub runner: Arc<GitRunner>,
    /// The settings that hold `git.author`.
    pub settings: Arc<SettingsService>,
}

impl MergePort for SettingsMerge {
    fn merge(
        &self,
        repo: std::path::PathBuf,
        target: String,
        source: String,
    ) -> BoxFuture<'_, Result<MergeOutcome, GitError>> {
        let mut port = GitMerge::new(Arc::clone(&self.runner));
        if let Some(author) = self.settings.get().git.author.clone() {
            port = port.with_author(author);
        }
        Box::pin(async move { port.merge(repo, target, source).await })
    }
}
