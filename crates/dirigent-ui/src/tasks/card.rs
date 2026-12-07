//! View model of one task card (P3, CO10): the text shown, the badges and the actions the state allows.
//! Pure; the component in `mod.rs` renders it as text nodes only.

use dirigent_types::{TaskState, TaskSummary};

use super::state::{Column, column_of};

/// An action a card offers. The server decides finally; the card only shows what the state allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction {
    /// Run the task in its worktree.
    Run,
    /// Show the diff against the base commit.
    Diff,
    /// Merge the task into its target branch (user only).
    Approve,
    /// Remove the worktree and branch after confirmation (user only).
    Reject,
    /// Answer the question the agent asked.
    Answer,
    /// Re-queue a task the global halt stopped, after the halt is released (user only; the server checks).
    Release,
}

/// The actions a card in `state` offers.
#[must_use]
pub fn actions_for(state: TaskState) -> Vec<TaskAction> {
    match state {
        TaskState::Draft => vec![TaskAction::Run],
        TaskState::Running => vec![TaskAction::Diff],
        TaskState::NeedsInput => vec![TaskAction::Answer],
        TaskState::Review => vec![TaskAction::Diff, TaskAction::Approve, TaskAction::Reject],
        TaskState::Halted => vec![TaskAction::Release],
        _ => Vec::new(),
    }
}

/// Badge text of a state.
#[must_use]
pub const fn state_label(state: TaskState) -> &'static str {
    match state {
        TaskState::Draft => "Draft",
        TaskState::Queued => "Queued",
        TaskState::Running => "Running",
        TaskState::NeedsInput => "Needs input",
        TaskState::Review => "Review",
        TaskState::Approved => "Approved",
        TaskState::Rejected => "Rejected",
        TaskState::Cancelled => "Cancelled",
        TaskState::Failed => "Failed",
        TaskState::BudgetExceeded => "Budget exceeded",
        TaskState::Halted => "Halted",
    }
}

/// The budget line of a card. The summary carries no usage, so an unknown cost is shown as `unknown`, never `0`.
#[must_use]
pub fn budget_text(used_micro: Option<u64>) -> String {
    match used_micro {
        Some(micro) => format!("{micro} micro-units"),
        None => "unknown".to_owned(),
    }
}

/// Everything one card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardView {
    /// Title, shown as text.
    pub title: String,
    /// Badge text of the state.
    pub state_label: &'static str,
    /// Column the card sits in.
    pub column: Column,
    /// Budget line.
    pub budget: String,
    /// Actions the state allows.
    pub actions: Vec<TaskAction>,
}

/// The view model of `task`. `used_micro` is the cost the board knows (`None` when unknown).
#[must_use]
pub fn card_view(task: &TaskSummary, used_micro: Option<u64>) -> CardView {
    CardView {
        title: task.title.clone(),
        state_label: state_label(task.state),
        column: column_of(task.state),
        budget: budget_text(used_micro),
        actions: actions_for(task.state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halted_offers_release_and_nothing_else() {
        assert_eq!(actions_for(TaskState::Halted), vec![TaskAction::Release]);
    }

    #[test]
    fn other_states_do_not_offer_release() {
        for state in
            [TaskState::Draft, TaskState::Running, TaskState::Review, TaskState::Failed, TaskState::Queued]
        {
            assert!(!actions_for(state).contains(&TaskAction::Release), "{state:?}");
        }
    }
}
