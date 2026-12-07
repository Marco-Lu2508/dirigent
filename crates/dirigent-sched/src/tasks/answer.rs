//! `TaskService::answer` (CO9): hands the user's answer of a question to the session of a task in `needs_input`.
//!
//! Rules: only `Actor::User` answers; the question must be an open question in the transcript of the session of the
//! task's LATEST run (else `NotFound`, and the spawner is not called); the state moves first by compare-and-set, so two
//! answers cannot both reach the agent, and moves back when the spawner refuses. The audit entry carries the task and
//! the (cut) question id, never the answer.

use dirigent_drivers::ask::Clock;
use dirigent_store::orch::AuditAction;
use dirigent_types::{Actor, QuestionId, QuestionResolution, TaskId, TaskState, TranscriptItem};
use serde_json::json;

use super::git_port::GitPort;
use super::review::lost;
use super::service::{TaskService, store_err};
use super::state::{TaskEvent, transition};
use crate::error::OrchError;
use crate::spawn::SessionSpawner;

/// Longest question id the audit payload keeps; the id comes from the agent.
const MAX_ID_CHARS: usize = 64;

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// Answers (or, with `Declined` or `Cancelled`, dismisses) the open question `request` of a task in `needs_input`
    /// and returns the task to `running`.
    ///
    /// # Errors
    ///
    /// `Forbidden` unless `by` is a user; `NotFound` for an unknown task, a task without a live session, or a
    /// question that is not open in that session; `InvalidTransition` unless the task is in `needs_input`; `Spawn`
    /// when the session refuses the answer (the task goes back to `needs_input`); `Store`.
    pub async fn answer(
        &self,
        id: &TaskId,
        request: QuestionId,
        resolution: QuestionResolution,
        by: Actor,
    ) -> Result<(), OrchError> {
        if !matches!(by, Actor::User(_)) {
            return Err(OrchError::Forbidden);
        }
        let inner = &self.inner;
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let (event, action) = match resolution {
            QuestionResolution::Answered { .. } => (TaskEvent::Answered, AuditAction::Answered),
            QuestionResolution::Declined | QuestionResolution::Cancelled => {
                (TaskEvent::Dismissed, AuditAction::Dismissed)
            }
        };
        transition(row.state, event)?;
        let run =
            inner.store.orch().latest_task_run(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let session = run.session.filter(|_| run.ended_at_ms.is_none()).ok_or(OrchError::NotFound)?;
        let transcript = inner.store.load_transcript(&session).map_err(|e| store_err(&e))?;
        let open = transcript.items.iter().any(
            |item| matches!(item, TranscriptItem::Question(q) if q.id == request && q.resolution.is_none()),
        );
        if !open {
            return Err(OrchError::NotFound);
        }
        if inner.advance(id, row.state, event)?.is_none() {
            return Err(lost(row.state, event));
        }
        if let Err(error) = inner.spawner.answer(session, request.clone(), resolution).await {
            match inner.store.orch().swap_task_state(id, TaskState::Running, TaskState::NeedsInput) {
                Ok(true) => inner.emit(id, TaskState::NeedsInput),
                Ok(false) => {}
                Err(revert) => {
                    tracing::warn!(task = id.as_str(), %revert, "returning the task to needs_input failed");
                }
            }
            return Err(error.into());
        }
        let question: String = request.as_str().chars().take(MAX_ID_CHARS).collect();
        inner.audit(by, action, id.as_str(), &json!({ "task": id.as_str(), "question": question }));
        Ok(())
    }
}
