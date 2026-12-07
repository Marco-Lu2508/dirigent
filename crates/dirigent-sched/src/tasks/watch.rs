//! The watcher of one task run (CO6): reads the session's events, charges the budget once per turn, and ends the run
//! exactly once. A run whose task is no longer `running` or `needs_input` (halted, cancelled) is left as it is: the
//! halt keeps its worktree and `cancel` ends the row itself.

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_drivers::ask::Clock;
use dirigent_store::orch::AuditAction;
use dirigent_types::{
    Actor, QuestionId, SessionEventKind, SessionId, SessionState, StopReason as TurnStop, TaskId, TaskRunId,
    TaskState, TranscriptItem,
};
use serde_json::json;
use tokio::sync::mpsc;

use super::git_port::GitPort;
use super::service::{Inner, lock};
use super::state::{BudgetDimension, TaskEvent};
use crate::budget::BudgetVerdict;
use crate::spawn::{SessionSpawner, StopReason};

/// What the watcher knows about its run.
pub(super) struct RunCtx {
    pub task: TaskId,
    pub run: TaskRunId,
    pub session: SessionId,
    pub worktree: PathBuf,
    pub base_commit: String,
}

/// How a run ended.
enum Ending {
    Finished,
    Failed(&'static str),
    Budget(BudgetDimension),
}

/// Follows the run until it ends. Never panics; every exit removes its handle from the registry.
pub(super) async fn watch<G: GitPort, S: SessionSpawner, C: Clock>(
    inner: Arc<Inner<G, S, C>>,
    ctx: RunCtx,
    mut events: mpsc::Receiver<SessionEventKind>,
) {
    let mut last_stop: Option<TurnStop> = None;
    let ending = loop {
        let Some(kind) = events.recv().await else { break Ending::Failed("event_stream_closed") };
        match kind {
            SessionEventKind::TurnEnded { stop_reason } => {
                if let BudgetVerdict::Exceeded(dimension) = inner.meter.charge_turn(&ctx.run) {
                    break Ending::Budget(dimension);
                }
                last_stop = Some(stop_reason);
            }
            SessionEventKind::ItemAdded(TranscriptItem::Question(request)) => {
                asked(&inner, &ctx, &request.id);
            }
            SessionEventKind::StateChanged(SessionState::Failed { .. }) => {
                break Ending::Failed("session_failed");
            }
            SessionEventKind::StateChanged(SessionState::Idle) => {
                if let Some(ending) = after_turn(last_stop.as_ref()) {
                    break ending;
                }
            }
            SessionEventKind::StateChanged(SessionState::Closed)
            | SessionEventKind::Closed
            | SessionEventKind::Deleted => {
                break after_turn(last_stop.as_ref()).unwrap_or(Ending::Failed("session_closed"));
            }
            _ => {}
        }
    };
    conclude(&inner, &ctx, ending).await;
    lock(&inner.watchers).remove(&ctx.run);
}

/// Longest question id the audit entry keeps; the id comes from the agent.
const MAX_ID_CHARS: usize = 64;

/// The agent asked a question during the run: `running -> needs_input`, audited as `asked` with the task and the
/// (cut) question id, never the question text. A task that is not `running` (already waiting, halted) is left alone.
fn asked<G: GitPort, S: SessionSpawner, C: Clock>(
    inner: &Inner<G, S, C>,
    ctx: &RunCtx,
    question: &QuestionId,
) {
    if !matches!(inner.store.orch().task_row(&ctx.task), Ok(Some(row)) if row.state == TaskState::Running) {
        return;
    }
    match inner.advance(&ctx.task, TaskState::Running, TaskEvent::AskDialog) {
        Ok(Some(_)) => {
            let id: String = question.as_str().chars().take(MAX_ID_CHARS).collect();
            let payload = json!({ "task": ctx.task.as_str(), "question": id });
            inner.audit(Actor::System, AuditAction::Asked, ctx.task.as_str(), &payload);
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(task = ctx.task.as_str(), %error, "the question was not recorded"),
    }
}

/// The ending once the session is idle or closed after a turn; `None` while it never finished one.
fn after_turn(last: Option<&TurnStop>) -> Option<Ending> {
    match last? {
        TurnStop::EndTurn => Some(Ending::Finished),
        TurnStop::Cancelled => Some(Ending::Failed("cancelled")),
        _ => Some(Ending::Failed("turn_failed")),
    }
}

async fn conclude<G: GitPort, S: SessionSpawner, C: Clock>(
    inner: &Inner<G, S, C>,
    ctx: &RunCtx,
    ending: Ending,
) {
    // The halt sets its flag before it stops the sessions: a close that follows is the halt's, not a failure.
    let halted = inner.halt.is_engaged();
    let state = match inner.store.orch().task_row(&ctx.task) {
        Ok(Some(row)) if matches!(row.state, TaskState::Running | TaskState::NeedsInput) => row.state,
        _ => return,
    };
    if halted && !matches!(ending, Ending::Finished) {
        return;
    }
    if let Ending::Budget(_) = ending
        && let Err(error) = inner.spawner.stop(ctx.session.clone(), StopReason::Budget).await
    {
        tracing::warn!(task = ctx.task.as_str(), code = error.code(), "stopping a run over budget failed");
    }
    let now = inner.clock.now_ms();
    let (outcome, event, action, payload) = match &ending {
        Ending::Finished => {
            match inner.git.diff(ctx.worktree.clone(), ctx.base_commit.clone()).await {
                Ok(files) => {
                    lock(&inner.diffs).insert(ctx.task.clone(), files);
                }
                Err(error) => tracing::warn!(task = ctx.task.as_str(), %error, "computing the diff failed"),
            }
            ("finished", TaskEvent::Finished, None, json!({}))
        }
        Ending::Failed(code) => {
            ("failed", TaskEvent::Failed, Some(AuditAction::Failed), json!({ "code": code }))
        }
        Ending::Budget(dimension) => (
            "budget_exceeded",
            TaskEvent::BudgetExceeded(*dimension),
            Some(AuditAction::BudgetExceeded),
            json!({ "dimension": format!("{dimension:?}") }),
        ),
    };
    match inner.advance(&ctx.task, state, event) {
        Ok(Some(_)) => {}
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(task = ctx.task.as_str(), %error, "the run end was refused");
            return;
        }
    }
    if let Err(error) = inner.store.orch().end_task_run(&ctx.run, outcome, now) {
        tracing::warn!(task = ctx.task.as_str(), %error, "ending the run row failed");
    }
    if let Some(action) = action {
        inner.audit(Actor::System, action, ctx.task.as_str(), &payload);
    }
}
