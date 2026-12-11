//! The task state machine. `transition` is the only place where a task state changes (design section 5).
//! Pure logic: no I/O, no clock, no async.

use dirigent_types::orch::TaskState;

use crate::error::OrchError;

/// The dimension of a task budget that was exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetDimension {
    /// Wall-clock runtime.
    Runtime,
    /// Agent turns.
    Turns,
    /// Cost in micro-units.
    Cost,
}

/// An event that may move a task from one state to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskEvent {
    /// The user submits a draft, or re-runs a failed or budget-exceeded task.
    Submit,
    /// A runner picked the task from the queue.
    Start,
    /// The agent asked a question that needs a human.
    AskDialog,
    /// The user answered the question.
    Answered,
    /// The user dismissed the question.
    Dismissed,
    /// The agent run ended normally.
    Finished,
    /// The agent run ended with an error.
    Failed,
    /// A budget limit stopped the run.
    BudgetExceeded(BudgetDimension),
    /// The global halt stopped the run.
    Halt,
    /// The global halt was released.
    Release,
    /// The user approved the review.
    Approve,
    /// The user rejected the review.
    Reject,
    /// The user cancelled the task.
    Cancel,
}

impl TaskEvent {
    /// The event name used in error messages.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Submit => "submit",
            Self::Start => "start",
            Self::AskDialog => "ask_dialog",
            Self::Answered => "answered",
            Self::Dismissed => "dismissed",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::BudgetExceeded(_) => "budget_exceeded",
            Self::Halt => "halt",
            Self::Release => "release",
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Cancel => "cancel",
        }
    }
}

/// Applies `event` to a task in state `from`.
///
/// Every pair not in the table is refused with [`OrchError::InvalidTransition`].
pub fn transition(from: TaskState, event: TaskEvent) -> Result<TaskState, OrchError> {
    use TaskEvent as E;
    use TaskState as S;
    let next = match (from, event) {
        (S::Draft | S::Failed | S::BudgetExceeded, E::Submit) | (S::Halted, E::Release) => S::Queued,
        (S::Queued, E::Start) | (S::NeedsInput, E::Answered | E::Dismissed) => S::Running,
        (S::Running, E::AskDialog) => S::NeedsInput,
        (S::Running, E::Finished) => S::Review,
        (S::Running, E::Failed) => S::Failed,
        (S::Running, E::BudgetExceeded(_)) => S::BudgetExceeded,
        (S::Running | S::NeedsInput, E::Halt) => S::Halted,
        (S::Review, E::Approve) => S::Approved,
        (S::Review, E::Reject) => S::Rejected,
        (S::Draft | S::Queued | S::Running | S::NeedsInput | S::Review | S::Halted, E::Cancel) => {
            S::Cancelled
        }
        _ => {
            return Err(OrchError::InvalidTransition {
                from: state_as_str(from).to_owned(),
                event: event.name().to_owned(),
            });
        }
    };
    Ok(next)
}

/// The serde name of a state, as stored in the `tasks.state` column.
#[must_use]
pub fn state_as_str(state: TaskState) -> &'static str {
    match state {
        TaskState::Draft => "draft",
        TaskState::Queued => "queued",
        TaskState::Running => "running",
        TaskState::NeedsInput => "needs_input",
        TaskState::Review => "review",
        TaskState::Approved => "approved",
        TaskState::Rejected => "rejected",
        TaskState::Failed => "failed",
        TaskState::BudgetExceeded => "budget_exceeded",
        TaskState::Halted => "halted",
        TaskState::Cancelled => "cancelled",
    }
}

/// Error of [`state_from_str`]: the text is not a task state name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTaskState(pub String);

/// Parses the serde name of a state. The match is exact: `"RUNNING"` is refused.
pub fn state_from_str(text: &str) -> Result<TaskState, UnknownTaskState> {
    Ok(match text {
        "draft" => TaskState::Draft,
        "queued" => TaskState::Queued,
        "running" => TaskState::Running,
        "needs_input" => TaskState::NeedsInput,
        "review" => TaskState::Review,
        "approved" => TaskState::Approved,
        "rejected" => TaskState::Rejected,
        "failed" => TaskState::Failed,
        "budget_exceeded" => TaskState::BudgetExceeded,
        "halted" => TaskState::Halted,
        "cancelled" => TaskState::Cancelled,
        other => return Err(UnknownTaskState(other.to_owned())),
    })
}
