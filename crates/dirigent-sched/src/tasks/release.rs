//! `TaskService::release` (REL1): moves a task the global halt stopped from `halted` back to `queued`.
//!
//! Rules:
//! - Only `Actor::User` may release; the check comes before anything is read.
//! - Refused with `OrchError::Halted` while the global halt is still engaged (the route answers 423).
//! - The transition goes through the state machine (`TaskEvent::Release`, a compare-and-set on the stored state) and
//!   is audited as `released` with the task id only, never the prompt.
//! - A release does NOT start the agent: the run path (`TaskService::run`) starts the queued task.

use dirigent_drivers::ask::Clock;
use dirigent_store::orch::AuditAction;
use dirigent_types::{Actor, TaskId};
use serde_json::json;

use super::git_port::GitPort;
use super::review::lost;
use super::service::{TaskService, store_err};
use super::state::TaskEvent;
use crate::error::OrchError;
use crate::spawn::SessionSpawner;

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// Re-queues a halted task. The task must be `halted` and the global halt released.
    ///
    /// # Errors
    ///
    /// `Forbidden` unless `by` is a user; `Halted` while the global halt is engaged; `NotFound` for an unknown task;
    /// `InvalidTransition` unless the task is `halted` (another caller may have released it first); `Store`.
    pub fn release(&self, id: &TaskId, by: Actor) -> Result<(), OrchError> {
        if !matches!(by, Actor::User(_)) {
            return Err(OrchError::Forbidden);
        }
        let inner = &self.inner;
        if inner.halt.is_engaged() {
            return Err(OrchError::Halted);
        }
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        if inner.advance(id, row.state, TaskEvent::Release)?.is_none() {
            return Err(lost(row.state, TaskEvent::Release));
        }
        inner.audit(by, AuditAction::Released, id.as_str(), &json!({ "task": id.as_str() }));
        Ok(())
    }
}
