//! The end of a delegation (CO3): the one place that writes the terminal state, the audit entry and the summary.

use dirigent_drivers::ask::Clock;
use dirigent_store::StoreError;
use dirigent_store::orch::AuditAction;
use dirigent_types::{Actor, DelegationId, SessionId, SessionState};
use serde_json::json;

use super::forward::Terminal;
use super::service::{Entry, Inner};
use super::types::{DelegationOutcome, DelegationSummary};
use crate::spawn::{SessionSpawner, SpawnError, StopReason};

/// A delegation that left the registry and still has to be written down.
pub(super) struct Ended {
    id: DelegationId,
    parent: SessionId,
    child: SessionId,
    outcome: DelegationOutcome,
    reason: Option<String>,
    turns: u32,
    excerpt: Option<String>,
    status: SessionState,
    actor: Actor,
    stop_child: Option<StopReason>,
}

impl Ended {
    /// The end seen by the event fold (the forwarder owns it).
    pub(super) fn from_terminal(id: &DelegationId, entry: Entry, terminal: Terminal) -> Self {
        Self {
            id: id.clone(),
            parent: entry.parent,
            child: entry.child,
            outcome: terminal.outcome,
            reason: terminal.reason,
            turns: entry.tracker.turns,
            excerpt: entry.tracker.excerpt,
            status: entry.tracker.status,
            actor: Actor::System,
            stop_child: terminal.stop_child.then_some(StopReason::Budget),
        }
    }

    /// The end caused by `stop`.
    pub(super) fn stopped(id: &DelegationId, entry: Entry, by: Actor, reason: StopReason) -> Self {
        let outcome = match reason {
            StopReason::Budget => DelegationOutcome::BudgetExceeded,
            StopReason::User | StopReason::Halt => DelegationOutcome::Stopped,
        };
        Self {
            id: id.clone(),
            parent: entry.parent,
            child: entry.child,
            outcome,
            reason: Some(stop_text(reason).to_owned()),
            turns: entry.tracker.turns,
            excerpt: entry.tracker.excerpt,
            status: SessionState::Closed,
            actor: by,
            stop_child: Some(reason),
        }
    }

    /// The child state stored in the row.
    fn final_state(&self) -> SessionState {
        match self.outcome {
            DelegationOutcome::Failed => {
                SessionState::Failed { reason: self.reason.clone().unwrap_or_default() }
            }
            DelegationOutcome::Done => self.status.clone(),
            DelegationOutcome::Stopped | DelegationOutcome::BudgetExceeded => SessionState::Closed,
        }
    }

    /// The audit entry of the end; a normal `done` has none (the parent's summary item is its record).
    fn audit(&self) -> Option<(AuditAction, serde_json::Value)> {
        let turns = self.turns;
        match self.outcome {
            DelegationOutcome::Done => None,
            DelegationOutcome::Failed => {
                Some((AuditAction::Failed, json!({ "code": "child_failed", "turns": turns })))
            }
            DelegationOutcome::Stopped => {
                let why = self.stop_child.map_or("child_closed", stop_text);
                Some((AuditAction::Stopped, json!({ "reason": why, "turns": turns })))
            }
            DelegationOutcome::BudgetExceeded => {
                Some((AuditAction::BudgetExceeded, json!({ "turns": turns })))
            }
        }
    }
}

fn stop_text(reason: StopReason) -> &'static str {
    match reason {
        StopReason::User => "stopped by user",
        StopReason::Budget => "budget exceeded",
        StopReason::Halt => "stopped by halt",
    }
}

impl<S: SessionSpawner, C: Clock> Inner<S, C> {
    /// Stops the child if it still runs, ends the row, then publishes the one summary. Holds no lock. An error of the
    /// child stop is returned after the row and the summary were written.
    pub(super) async fn conclude(&self, ended: Ended) -> Result<(), SpawnError> {
        let stopped = match ended.stop_child {
            Some(reason) => self.spawner.stop(ended.child.clone(), reason).await,
            None => Ok(()),
        };
        let audit = ended.audit();
        let state = ended.final_state();
        let write = self.store.orch().end_delegation(
            &ended.id,
            &state,
            audit.as_ref().map(|(action, payload)| (ended.actor.clone(), *action, payload)),
        );
        match write {
            Ok(()) => {}
            // Ended elsewhere: that end owns the summary.
            Err(StoreError::Conflict(_)) => return stopped,
            Err(error) => {
                tracing::warn!(delegation = ended.id.as_str(), %error, "ending a delegation row failed");
            }
        }
        let reason = ended.reason.as_deref().map(super::forward::excerpt);
        self.sink
            .summary(DelegationSummary {
                delegation: ended.id,
                parent: ended.parent,
                child: ended.child,
                outcome: ended.outcome,
                turns: ended.turns,
                last_message_excerpt: ended.excerpt,
                reason,
            })
            .await;
        stopped
    }
}
