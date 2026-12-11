//! Acceptance tests of the task state machine (CO5).

use dirigent_sched::error::OrchError;
use dirigent_sched::tasks::state::{BudgetDimension, TaskEvent, state_as_str, state_from_str, transition};
use dirigent_types::orch::TaskState;

const ALL_STATES: [TaskState; 11] = [
    TaskState::Draft,
    TaskState::Queued,
    TaskState::Running,
    TaskState::NeedsInput,
    TaskState::Review,
    TaskState::Approved,
    TaskState::Rejected,
    TaskState::Failed,
    TaskState::BudgetExceeded,
    TaskState::Halted,
    TaskState::Cancelled,
];

fn all_events() -> Vec<TaskEvent> {
    vec![
        TaskEvent::Submit,
        TaskEvent::Start,
        TaskEvent::AskDialog,
        TaskEvent::Answered,
        TaskEvent::Dismissed,
        TaskEvent::Finished,
        TaskEvent::Failed,
        TaskEvent::BudgetExceeded(BudgetDimension::Runtime),
        TaskEvent::Halt,
        TaskEvent::Release,
        TaskEvent::Approve,
        TaskEvent::Reject,
        TaskEvent::Cancel,
    ]
}

/// The expected result of the table, written out independently of the implementation.
fn expected(from: TaskState, event: TaskEvent) -> Option<TaskState> {
    use TaskEvent as E;
    use TaskState as S;
    match (from, event) {
        (S::Draft | S::Failed | S::BudgetExceeded, E::Submit) | (S::Halted, E::Release) => Some(S::Queued),
        (S::Queued, E::Start) | (S::NeedsInput, E::Answered | E::Dismissed) => Some(S::Running),
        (S::Running, E::AskDialog) => Some(S::NeedsInput),
        (S::Running, E::Finished) => Some(S::Review),
        (S::Running, E::Failed) => Some(S::Failed),
        (S::Running, E::BudgetExceeded(_)) => Some(S::BudgetExceeded),
        (S::Running | S::NeedsInput, E::Halt) => Some(S::Halted),
        (S::Review, E::Approve) => Some(S::Approved),
        (S::Review, E::Reject) => Some(S::Rejected),
        (S::Draft | S::Queued | S::Running | S::NeedsInput | S::Review | S::Halted, E::Cancel) => {
            Some(S::Cancelled)
        }
        _ => None,
    }
}

fn step(from: TaskState, event: TaskEvent) -> TaskState {
    match transition(from, event) {
        Ok(next) => next,
        Err(err) => panic!("transition {from:?} + {event:?} should be allowed: {err:?}"),
    }
}

#[test]
fn full_table_cell_by_cell() {
    let mut cells = 0;
    for from in ALL_STATES {
        for event in all_events() {
            cells += 1;
            match expected(from, event) {
                Some(next) => assert_eq!(transition(from, event), Ok(next), "{from:?} + {event:?}"),
                None => assert!(
                    matches!(transition(from, event), Err(OrchError::InvalidTransition { .. })),
                    "{from:?} + {event:?} must be refused"
                ),
            }
        }
    }
    assert_eq!(cells, 143);
}

#[test]
fn refused_transition_names_state_and_event() {
    let err = transition(TaskState::Halted, TaskEvent::Start).unwrap_err();
    assert_eq!(err, OrchError::InvalidTransition { from: "halted".to_owned(), event: "start".to_owned() });
}

#[test]
fn halted_refuses_start_then_release_then_start() {
    assert!(transition(TaskState::Halted, TaskEvent::Start).is_err());
    let queued = step(TaskState::Halted, TaskEvent::Release);
    assert_eq!(queued, TaskState::Queued);
    assert_eq!(step(queued, TaskEvent::Start), TaskState::Running);
}

#[test]
fn ask_dialog_then_answered_returns_to_running() {
    let asking = step(TaskState::Running, TaskEvent::AskDialog);
    assert_eq!(asking, TaskState::NeedsInput);
    assert_eq!(step(asking, TaskEvent::Answered), TaskState::Running);
}

#[test]
fn approved_refuses_every_event() {
    for event in all_events() {
        assert!(
            matches!(transition(TaskState::Approved, event), Err(OrchError::InvalidTransition { .. })),
            "approved + {event:?}"
        );
    }
}

#[test]
fn failed_allows_resubmit() {
    assert_eq!(step(TaskState::Failed, TaskEvent::Submit), TaskState::Queued);
}

#[test]
fn state_names_round_trip() {
    for state in ALL_STATES {
        assert_eq!(state_from_str(state_as_str(state)).ok(), Some(state));
    }
    assert!(state_from_str("RUNNING").is_err());
}
