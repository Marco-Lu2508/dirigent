//! The global kill switch (CO8): `engage` refuses new work at once and stops every running session, `release` lifts
//! the flag.
//!
//! Concurrency rules:
//! - [`Halt::is_engaged`] reads one `AtomicBool` and nothing else, so the hot path of `DelegationService::start` never
//!   waits. The flag is written only while the `gate` is held.
//! - `engage` and `release` are serialised by an async `gate` (a `tokio::sync::Mutex`, held across the awaits on
//!   purpose: it only orders the two commands, nothing on the read path takes it). Two engages give one audit row (the
//!   second finds the flag set and returns an empty report); an engage and a release run one after the other, so the
//!   flag, the `orch_halt` row and the audit log always agree on the final state.
//! - No std lock is held across an await and no task is spawned: the stop fan-out is a `buffer_unordered` stream polled
//!   by the caller of `engage`, so dropping the future drops every pending stop.
//! - A stop that returns an error or does not answer within the stop timeout counts as failed; the others go on. With
//!   [`STOP_CONCURRENCY`] stops in flight the worst case for N sessions is `ceil(N / 16) * stop_timeout`.
//! - A start that passed the flag check just before `engage` set it may create its child after the first listing, so
//!   the sweep lists the active runs again (at most [`MAX_SWEEPS`] passes) and stops what is new. A child created after
//!   the last pass is not covered: the flag only keeps *new* starts out.
//! - Order of writes: flag, then the `orch_halt` row (so a crash during the sweep still restores the halt), then the
//!   stops, then one `halted` audit entry with the counts and ids of the report (never prompt text).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dirigent_drivers::ask::Clock;
use dirigent_store::Store;
use dirigent_store::orch::AuditAction;
use dirigent_types::{Actor, OrchEvent, SessionId, TaskId, TaskState};
use futures::StreamExt;
use futures::stream;
use serde_json::json;
use tokio::sync::{Mutex, broadcast};

use crate::delegation::HaltCheck;
use crate::error::OrchError;
use crate::spawn::{SessionSpawner, SpawnError, StopReason};

/// Sessions stopped at the same time.
pub const STOP_CONCURRENCY: usize = 16;
/// How long one stop may take before it counts as failed.
pub const DEFAULT_STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// Listing passes of one `engage` (the first plus the re-checks for sessions that appeared meanwhile).
pub const MAX_SWEEPS: usize = 3;
const EVENT_CAPACITY: usize = 256;

/// What `engage` did to the running sessions. Both lists are sorted by session id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HaltReport {
    /// Sessions that were stopped (or were already gone).
    pub stopped: Vec<SessionId>,
    /// Sessions whose stop failed or timed out; they may still run.
    pub failed: Vec<SessionId>,
}

/// The global halt. Share it as `Arc<Halt<..>>`; it is also the [`HaltCheck`] of the delegation service.
pub struct Halt<S: SessionSpawner, C: Clock> {
    store: Arc<Store>,
    spawner: S,
    clock: C,
    flag: AtomicBool,
    gate: Mutex<()>,
    events: broadcast::Sender<OrchEvent>,
    stop_timeout: Duration,
}

impl<S: SessionSpawner, C: Clock> Halt<S, C> {
    /// Reads the saved halt: an engaged halt survives a restart.
    ///
    /// # Errors
    ///
    /// `OrchError::Store` when the row cannot be read.
    pub fn load(store: Arc<Store>, spawner: S, clock: C) -> Result<Self, OrchError> {
        let engaged =
            store.orch().load_halt().map_err(|e| store_err(&e))?.is_some_and(|record| record.engaged);
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        Ok(Self {
            store,
            spawner,
            clock,
            flag: AtomicBool::new(engaged),
            gate: Mutex::new(()),
            events,
            stop_timeout: DEFAULT_STOP_TIMEOUT,
        })
    }

    /// Sets how long one stop may take (default [`DEFAULT_STOP_TIMEOUT`]).
    #[must_use]
    pub fn with_stop_timeout(mut self, timeout: Duration) -> Self {
        self.stop_timeout = timeout;
        self
    }

    /// The events this halt publishes (`Halted`, `TaskState`). A receiver that falls behind loses the oldest events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<OrchEvent> {
        self.events.subscribe()
    }

    /// `true` while the halt is engaged. Reads the flag only.
    #[must_use]
    pub fn is_engaged(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// Engages the halt: new work is refused at once, then the row is written and every active run is stopped with
    /// `StopReason::Halt`. A task whose session stopped moves to `halted` (its worktree stays). Engaging an engaged
    /// halt does nothing and returns an empty report.
    ///
    /// # Errors
    ///
    /// `OrchError::Forbidden` unless `by` is a user; `OrchError::Store` when the row cannot be written (the flag is
    /// cleared again and nothing was stopped) or the runs cannot be listed. A failed stop is not an error: see
    /// [`HaltReport`].
    pub async fn engage(&self, by: Actor) -> Result<HaltReport, OrchError> {
        let Actor::User(user) = &by else { return Err(OrchError::Forbidden) };
        let _gate = self.gate.lock().await;
        if self.flag.swap(true, Ordering::SeqCst) {
            return Ok(HaltReport::default());
        }
        if let Err(error) = self.store.orch().save_halt(true, user) {
            // Nothing was stopped yet: the flag goes back so the state matches the error.
            self.flag.store(false, Ordering::SeqCst);
            return Err(store_err(&error));
        }
        let (report, moved) = self.sweep().await?;
        let payload = json!({
            "stopped": report.stopped.len(), "failed": report.failed.len(), "tasks_halted": moved.len(),
            "stopped_ids": report.stopped, "failed_ids": report.failed, "at_ms": self.clock.now_ms(),
        });
        if let Err(error) = self.store.orch_audit().record(by, AuditAction::Halted, "halt", &payload) {
            tracing::warn!(%error, "recording the halt in the audit log failed");
        }
        for task in moved {
            let _ = self.events.send(OrchEvent::TaskState { task, state: TaskState::Halted });
        }
        let _ = self.events.send(OrchEvent::Halted { engaged: true });
        Ok(report)
    }

    /// Releases the halt: new work is accepted again. Halted tasks stay `halted` until the user releases each one
    /// (`TaskEvent::Release`). Releasing a halt that is not engaged does nothing.
    ///
    /// # Errors
    ///
    /// `OrchError::Forbidden` unless `by` is a user; `OrchError::Store` when the row or the audit entry cannot be
    /// written (the halt stays engaged).
    pub async fn release(&self, by: Actor) -> Result<(), OrchError> {
        let Actor::User(user) = &by else { return Err(OrchError::Forbidden) };
        let _gate = self.gate.lock().await;
        if !self.flag.load(Ordering::SeqCst) {
            return Ok(());
        }
        let orch = self.store.orch();
        orch.save_halt(false, user).map_err(|e| store_err(&e))?;
        let payload = json!({ "at_ms": self.clock.now_ms() });
        if let Err(error) =
            self.store.orch_audit().record(by.clone(), AuditAction::Released, "halt", &payload)
        {
            if let Err(undo) = orch.save_halt(true, user) {
                tracing::warn!(error = %undo, "restoring the halt row failed");
            }
            return Err(store_err(&error));
        }
        self.flag.store(false, Ordering::SeqCst);
        let _ = self.events.send(OrchEvent::Halted { engaged: false });
        Ok(())
    }

    /// Lists the active runs and stops each session once; returns the report and the tasks moved to `halted`.
    async fn sweep(&self) -> Result<(HaltReport, Vec<TaskId>), OrchError> {
        let mut report = HaltReport::default();
        let mut moved = Vec::new();
        let mut seen = BTreeSet::new();
        for _ in 0..MAX_SWEEPS {
            let runs = self.store.orch().list_active_runs().map_err(|e| store_err(&e))?;
            let fresh: BTreeMap<SessionId, Option<TaskId>> = runs
                .into_iter()
                .filter(|run| !seen.contains(&run.session))
                .map(|run| (run.session, run.task))
                .collect();
            if fresh.is_empty() {
                break;
            }
            seen.extend(fresh.keys().cloned());
            let results: Vec<(SessionId, bool)> = stream::iter(fresh.keys().cloned())
                .map(|id| async move { (id.clone(), self.stop_one(id).await) })
                .buffer_unordered(STOP_CONCURRENCY)
                .collect()
                .await;
            for (session, stopped) in results {
                if !stopped {
                    report.failed.push(session);
                    continue;
                }
                if let Some(Some(task)) = fresh.get(&session)
                    && self.move_task(task)
                    && !moved.contains(task)
                {
                    moved.push(task.clone());
                }
                report.stopped.push(session);
            }
        }
        report.stopped.sort();
        report.failed.sort();
        Ok((report, moved))
    }

    /// One stop with the timeout; `true` when the session is stopped or already gone.
    async fn stop_one(&self, id: SessionId) -> bool {
        match tokio::time::timeout(self.stop_timeout, self.spawner.stop(id.clone(), StopReason::Halt)).await {
            Ok(Ok(()) | Err(SpawnError::NotFound)) => true,
            Ok(Err(error)) => {
                tracing::warn!(session = id.as_str(), code = error.code(), "stopping a session failed");
                false
            }
            Err(_) => {
                tracing::warn!(session = id.as_str(), "stopping a session timed out");
                false
            }
        }
    }

    /// Moves a task to `halted` (state machine event `Halt`); `true` when it moved.
    ///
    /// The move is a compare-and-set from the state it was read in (`running` or `needs_input`): a watcher
    /// that finished the task meanwhile (`review`) wins the race and the halt does not overwrite its result.
    /// A `needs_input` task moves too — its session is stopped by the sweep either way, and `halted` keeps it
    /// releasable (queued after the halt release) instead of stranded in `needs_input` over a dead session.
    fn move_task(&self, task: &TaskId) -> bool {
        for from in [TaskState::Running, TaskState::NeedsInput] {
            match self.store.orch().swap_task_state(task, from, TaskState::Halted) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(task = task.as_str(), %error, "saving the task state failed");
                    return false;
                }
            }
        }
        false
    }
}

impl<S: SessionSpawner, C: Clock> HaltCheck for Halt<S, C> {
    fn is_engaged(&self) -> bool {
        Halt::is_engaged(self)
    }
}

fn store_err(error: &dirigent_store::StoreError) -> OrchError {
    OrchError::Store(error.to_string())
}
