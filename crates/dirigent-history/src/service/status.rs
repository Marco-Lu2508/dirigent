//! What the service reports about itself, and the state the worker shares with callers.

use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dirigent_types::AgentId;

/// What the worker is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServicePhase {
    /// Looking for new, changed and removed sessions (or waiting to: work is queued).
    Scanning,
    /// Reading changed sessions into the full-text index.
    Indexing,
    /// Nothing queued and nothing pending: the catalog and the index are up to date.
    Idle,
}

/// A snapshot of the service, for a status endpoint and for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceStatus {
    /// What the worker is doing right now.
    pub phase: ServicePhase,
    /// Sessions in the catalog.
    pub sessions: u64,
    /// Sessions the full-text index does not hold in their current state yet.
    pub pending: u64,
    /// Locations that could not be read at their last change (they are retried when they change).
    pub failed: u64,
    /// Grows whenever listed or searchable data changed; the number the change callback receives.
    pub revision: u64,
    /// Agents whose store cannot be watched (missing directory, watcher limit): they are rescanned periodically.
    pub polled: Vec<AgentId>,
    /// Unreadable locations per agent (only agents that have any).
    pub failed_by_agent: Vec<(AgentId, u64)>,
    /// When each agent's store was last scanned to completion, in milliseconds since the Unix epoch.
    pub scanned_ms: Vec<(AgentId, i64)>,
    /// The latest problem the worker met (a failing scan, index or catalog), for logs and a status page.
    pub last_error: Option<String>,
}

struct State {
    jobs: usize,
    phase: ServicePhase,
    polled: Vec<AgentId>,
    last_error: Option<String>,
    scanned_ms: Vec<(AgentId, i64)>,
}

/// State shared between the worker and the callers; a mutex with a condition variable so that waiting for
/// "idle" is a blocking wait, not a polling loop.
pub(crate) struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    pub(super) fn new() -> Self {
        let state = State {
            jobs: 0,
            phase: ServicePhase::Scanning,
            polled: Vec::new(),
            last_error: None,
            scanned_ms: Vec::new(),
        };
        Self { state: Mutex::new(state), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a job that was sent to the worker.
    pub(super) fn job_queued(&self) {
        self.lock().jobs += 1;
    }

    /// Takes back a job whose sending failed.
    pub(super) fn job_dropped(&self) {
        self.job_finished(1);
    }

    /// `count` jobs are done; the service is idle when none are left.
    pub(super) fn job_finished(&self, count: usize) {
        let mut state = self.lock();
        state.jobs = state.jobs.saturating_sub(count);
        if state.jobs == 0 {
            state.phase = ServicePhase::Idle;
        }
        drop(state);
        self.changed.notify_all();
    }

    pub(super) fn set_phase(&self, phase: ServicePhase) {
        self.lock().phase = phase;
        self.changed.notify_all();
    }

    pub(super) fn set_polled(&self, polled: Vec<AgentId>) {
        self.lock().polled = polled;
    }

    /// Notes that `agent`'s store was scanned to completion just now.
    pub(super) fn set_scanned(&self, agent: &AgentId) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX));
        let mut state = self.lock();
        match state.scanned_ms.iter_mut().find(|(known, _)| known == agent) {
            Some((_, at)) => *at = now,
            None => state.scanned_ms.push((agent.clone(), now)),
        }
    }

    pub(super) fn set_error(&self, message: String) {
        self.lock().last_error = Some(message);
    }

    /// Blocks until the worker has nothing queued and is idle, or `timeout` passes; `true` when idle.
    pub(super) fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            if state.jobs == 0 && state.phase == ServicePhase::Idle {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else {
                return false;
            };
            state = self.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    pub(super) fn snapshot(&self, catalog_file: &Path, revision: u64) -> ServiceStatus {
        let (sessions, pending, failed) = super::sql::counts(catalog_file).unwrap_or_default();
        let state = self.lock();
        // Queued work that the worker has not picked up yet still means "busy".
        let phase = if state.jobs > 0 && state.phase == ServicePhase::Idle {
            ServicePhase::Scanning
        } else {
            state.phase
        };
        ServiceStatus {
            phase,
            sessions,
            pending,
            failed,
            revision,
            polled: state.polled.clone(),
            failed_by_agent: super::sql::failed_by_agent(catalog_file),
            scanned_ms: state.scanned_ms.clone(),
            last_error: state.last_error.clone(),
        }
    }
}
