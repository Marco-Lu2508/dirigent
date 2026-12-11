//! Folding the child's events into progress (CO3) and the task that reads the child's event channel.
//!
//! Lifetime: exactly one forwarder task per running delegation. It ends when (a) the child reaches a terminal state,
//! (b) the event channel closes, (c) `stop` took the delegation (the `cancel` receiver fires), or (d) the service is
//! dropped (the task is aborted). Every exit drops its [`LiveGuard`]. Progress is published while the registry lock is
//! held, and only while the delegation is still registered, so no progress event can follow the end of a delegation.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dirigent_drivers::ask::Clock;
use dirigent_redact::{SecretSet, redact_text};
use dirigent_types::{
    AskPolicy, DelegationId, DelegationProgress, OrchEvent, QuestionResolution, SessionEventKind, SessionId,
    SessionState, StopReason as TurnStop, TaskBudget, TranscriptItem,
};
use tokio::sync::{mpsc, oneshot};

use super::MAX_EXCERPT_CHARS;
use super::end::Ended;
use super::service::Inner;
use super::types::DelegationOutcome;
use crate::spawn::SessionSpawner;

/// Characters of a message kept before redaction. A secret cut by this cap lies beyond the excerpt anyway.
const RAW_CAP_CHARS: usize = 4096;

/// A redacted excerpt of `text`: the first [`MAX_EXCERPT_CHARS`] characters after secret-shaped values were replaced.
#[must_use]
pub fn excerpt(text: &str) -> String {
    let raw: String = text.chars().take(RAW_CAP_CHARS).collect();
    redact_text(&raw, &SecretSet::new()).chars().take(MAX_EXCERPT_CHARS).collect()
}

/// Counts the live forwarder tasks of a service; the guard lives inside the task future.
pub(super) struct LiveGuard(Arc<AtomicUsize>);

impl LiveGuard {
    pub(super) fn new(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(counter))
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How a delegation ended, as seen by the event fold.
pub(super) struct Terminal {
    pub outcome: DelegationOutcome,
    pub reason: Option<String>,
    /// The child still runs and must be stopped with `StopReason::Budget`.
    pub stop_child: bool,
}

/// What one child event means.
pub(super) enum Fold {
    Ignore,
    Progress,
    Terminal(Terminal),
}

/// What the fold of the child's events knows so far.
pub(super) struct Tracker {
    pub status: SessionState,
    pub turns: u32,
    pub excerpt: Option<String>,
    pub updated_at_ms: i64,
    /// Clock reading when the child started; the runtime budget is measured from here.
    started_ms: i64,
    /// Highest cumulative cost the child reported (`UsageUpdated`), in micro-units.
    cost_micro: u64,
    message: Option<dirigent_types::MessageId>,
    buffer: String,
    last_stop: Option<TurnStop>,
}

impl Tracker {
    pub(super) fn new(now_ms: i64) -> Self {
        Self {
            status: SessionState::Starting,
            turns: 0,
            excerpt: None,
            updated_at_ms: now_ms,
            started_ms: now_ms,
            cost_micro: 0,
            message: None,
            buffer: String::new(),
            last_stop: None,
        }
    }

    pub(super) fn snapshot(&self) -> DelegationProgress {
        DelegationProgress {
            status: self.status.clone(),
            turns: self.turns,
            last_message_excerpt: self.excerpt.clone(),
            updated_at_ms: self.updated_at_ms,
        }
    }

    /// The outcome once the child is idle or closed after a turn; `None` while it never finished a turn.
    fn finished_turn(&self) -> Option<Terminal> {
        let (outcome, reason) = match self.last_stop.as_ref()? {
            TurnStop::EndTurn => (DelegationOutcome::Done, None),
            TurnStop::Cancelled => (DelegationOutcome::Stopped, None),
            other => (DelegationOutcome::Failed, Some(excerpt(&format!("turn ended: {other:?}")))),
        };
        Some(Terminal { outcome, reason, stop_child: false })
    }

    pub(super) fn fold(&mut self, kind: SessionEventKind, budget: &TaskBudget, now_ms: i64) -> Fold {
        match kind {
            SessionEventKind::StateChanged(state) => {
                self.status = state.clone();
                match state {
                    SessionState::Failed { reason } => failed(&reason),
                    SessionState::Closed => self.closed(),
                    SessionState::Idle => self.finished_turn().map_or(Fold::Progress, Fold::Terminal),
                    _ => Fold::Progress,
                }
            }
            SessionEventKind::TurnEnded { stop_reason } => {
                self.turns = self.turns.saturating_add(1);
                self.last_stop = Some(stop_reason);
                if self.turns > budget.max_turns {
                    let reason = Some(format!("turn limit of {} exceeded", budget.max_turns));
                    return Fold::Terminal(Terminal {
                        outcome: DelegationOutcome::BudgetExceeded,
                        reason,
                        stop_child: true,
                    });
                }
                if runtime_exceeded(self.started_ms, now_ms, budget) {
                    let reason = Some(format!("runtime limit of {}s exceeded", budget.max_runtime_secs));
                    return Fold::Terminal(Terminal {
                        outcome: DelegationOutcome::BudgetExceeded,
                        reason,
                        stop_child: true,
                    });
                }
                Fold::Progress
            }
            SessionEventKind::UsageUpdated(usage) => {
                // The reported cost is cumulative for the session; the limit is a ceiling on it, so the run
                // is only stopped once the reported cumulative cost passes the limit. Token counts have no
                // budget dimension of their own (`TaskBudget` carries none) and are not compared.
                if let Some(cost) = usage.cost {
                    let cumulative = u64::try_from(cost.amount_micros).unwrap_or(0);
                    self.cost_micro = self.cost_micro.max(cumulative);
                    if let Some(limit) = budget.max_cost_micro
                        && self.cost_micro > limit
                    {
                        let reason = Some(format!("cost limit of {limit} exceeded"));
                        return Fold::Terminal(Terminal {
                            outcome: DelegationOutcome::BudgetExceeded,
                            reason,
                            stop_child: true,
                        });
                    }
                }
                Fold::Progress
            }
            SessionEventKind::ItemAdded(TranscriptItem::AgentMessage { id, text }) => {
                self.message = Some(id);
                self.buffer = text.chars().take(RAW_CAP_CHARS).collect();
                self.excerpt = Some(excerpt(&self.buffer));
                Fold::Progress
            }
            SessionEventKind::AgentMessageChunk { id, text } => {
                if self.message.as_ref() != Some(&id) {
                    self.message = Some(id);
                    self.buffer.clear();
                }
                let room = RAW_CAP_CHARS.saturating_sub(self.buffer.chars().count());
                self.buffer.extend(text.chars().take(room));
                self.excerpt = Some(excerpt(&self.buffer));
                Fold::Ignore
            }
            SessionEventKind::Closed => {
                self.status = SessionState::Closed;
                self.closed()
            }
            SessionEventKind::Deleted => {
                self.status = SessionState::Closed;
                let reason = Some("child session deleted".to_owned());
                Fold::Terminal(Terminal { outcome: DelegationOutcome::Stopped, reason, stop_child: false })
            }
            _ => Fold::Ignore,
        }
    }

    fn closed(&self) -> Fold {
        match self.finished_turn() {
            Some(done) => Fold::Terminal(done),
            None => failed("child session closed before finishing"),
        }
    }
}

fn failed(reason: &str) -> Fold {
    Fold::Terminal(Terminal {
        outcome: DelegationOutcome::Failed,
        reason: Some(excerpt(reason)),
        stop_child: false,
    })
}

/// Whether the runtime budget is used up at `now_ms` (reached counts as exceeded, as in the ledger).
fn runtime_exceeded(started_ms: i64, now_ms: i64, budget: &TaskBudget) -> bool {
    if budget.max_runtime_secs == 0 {
        return false;
    }
    let limit_ms = i64::try_from(budget.max_runtime_secs).unwrap_or(i64::MAX).saturating_mul(1_000);
    now_ms.saturating_sub(started_ms) >= limit_ms
}

/// What `apply` decided.
pub(super) enum Step {
    Continue,
    /// The delegation is no longer registered: `stop` ended it.
    Gone,
    /// The delegation ended here; the caller concludes it (no lock held).
    End(Box<Ended>),
}

impl<S: SessionSpawner, C: Clock> Inner<S, C> {
    /// Folds one child event under the registry lock. Never awaits.
    pub(super) fn apply(&self, id: &DelegationId, kind: Option<SessionEventKind>) -> Step {
        let mut registry = self.lock();
        let Some(entry) = registry.get_mut(id) else { return Step::Gone };
        let now = self.clock.now_ms();
        let budget = entry.budget;
        let fold = match kind {
            Some(kind) => entry.tracker.fold(kind, &budget, now),
            None => failed("child event stream closed"),
        };
        if matches!(fold, Fold::Ignore) {
            return Step::Continue;
        }
        entry.tracker.updated_at_ms = now;
        let event =
            OrchEvent::DelegationProgress { delegation: id.clone(), progress: entry.tracker.snapshot() };
        self.sink.progress(&entry.parent, event);
        let Fold::Terminal(terminal) = fold else { return Step::Continue };
        match registry.remove(id) {
            Some(entry) => Step::End(Box::new(Ended::from_terminal(id, entry, terminal))),
            None => Step::Gone,
        }
    }

    /// Ends a delegation whose runtime budget expired while its turn was still running (the forwarder timer).
    /// Never awaits.
    pub(super) fn expire(&self, id: &DelegationId) -> Step {
        let mut registry = self.lock();
        let Some(entry) = registry.remove(id) else { return Step::Gone };
        let terminal = Terminal {
            outcome: DelegationOutcome::BudgetExceeded,
            reason: Some(format!("runtime limit of {}s exceeded", entry.budget.max_runtime_secs)),
            stop_child: true,
        };
        Step::End(Box::new(Ended::from_terminal(id, entry, terminal)))
    }

    /// The child, ask policy and budget of a registered delegation, for the forwarder's own gates.
    pub(super) fn entry_info(&self, id: &DelegationId) -> Option<(SessionId, AskPolicy, TaskBudget)> {
        let registry = self.lock();
        registry.get(id).map(|entry| (entry.child.clone(), entry.ask, entry.budget))
    }
}

/// The forwarder task of one delegation. See the module documentation for when it ends.
///
/// Two server-side gates live here because the ask policy and the budget never reach the driver's session
/// (there is no such control; see the server spawner): a child question under `AskPolicy::FailClosed` is
/// answered `Declined` at once through the spawner, and the runtime budget is a wall-clock timer that ends
/// the delegation (stopping the child) even while a turn never finishes. `AskUser` keeps the driver's own
/// dialog behaviour; `AutoDefault` is not wired to a configured default and also stays with the driver.
pub(super) async fn run<S: SessionSpawner, C: Clock>(
    inner: Arc<Inner<S, C>>,
    id: DelegationId,
    mut events: mpsc::Receiver<SessionEventKind>,
    mut cancel: oneshot::Receiver<()>,
    _live: LiveGuard,
) {
    let runtime = inner.entry_info(&id).map_or(0, |(_, _, budget)| budget.max_runtime_secs);
    let timer = async move {
        match runtime {
            0 => std::future::pending::<()>().await,
            secs => tokio::time::sleep(Duration::from_secs(secs)).await,
        }
    };
    tokio::pin!(timer);
    loop {
        let next = tokio::select! {
            biased;
            () = &mut timer => {
                if let Step::End(ended) = inner.expire(&id)
                    && let Err(error) = inner.conclude(*ended).await
                {
                    tracing::warn!(delegation = id.as_str(), %error, "stopping the child of a runtime-expired delegation failed");
                }
                return;
            }
            _ = &mut cancel => return,
            next = events.recv() => next,
        };
        // FailClosed gate: the child must not wait for a human nobody asks. Answer before folding.
        if let Some(SessionEventKind::ItemAdded(TranscriptItem::Question(request))) = &next
            && let Some((child, AskPolicy::FailClosed, _)) = inner.entry_info(&id)
            && let Err(error) =
                inner.spawner.answer(child, request.id.clone(), QuestionResolution::Declined).await
        {
            tracing::warn!(
                delegation = id.as_str(),
                code = error.code(),
                "answering a child question fail-closed failed"
            );
        }
        match inner.apply(&id, next) {
            Step::Continue => {}
            Step::Gone => return,
            Step::End(ended) => {
                if let Err(error) = inner.conclude(*ended).await {
                    tracing::warn!(delegation = id.as_str(), %error, "stopping the child of an ended delegation failed");
                }
                return;
            }
        }
    }
}
