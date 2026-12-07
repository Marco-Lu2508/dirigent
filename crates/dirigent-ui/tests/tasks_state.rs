//! Native tests of the task board (P3, CO10). The pure modules are included by path, as the other UI tests include
//! theirs; the DOM components are only compiled for wasm32 and are not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/tasks/card.rs"]
mod card;
#[path = "../src/tasks/draft.rs"]
mod draft;
#[path = "../src/tasks/state.rs"]
mod state;
#[path = "../src/windowing.rs"]
mod windowing;

use std::time::Instant;

use dirigent_types::{AskPolicy, OrchEvent, ProjectId, SandboxPolicy, TaskId, TaskState, TaskSummary};
use state::{Column, KeyGen, Row, TaskBoardState};

/// Builds `count` synthetic tasks, spread over two projects, in `Queued` state.
#[allow(clippy::cast_possible_wrap)] // Test indices are far below i64::MAX.
fn fixture(count: usize) -> Vec<TaskSummary> {
    (0..count)
        .map(|i| TaskSummary {
            id: TaskId::new(format!("t{i}")),
            project: ProjectId::new(if i % 2 == 0 { "P1" } else { "P2" }),
            title: format!("synthetic task {i}"),
            state: TaskState::Queued,
            updated_at_ms: 1_700_000_000_000 + i as i64,
        })
        .collect()
}

/// A board holding the 1,000-task fixture under project P1 and P2.
fn board_1000() -> TaskBoardState {
    let mut board = TaskBoardState::default();
    let tasks = fixture(1000);
    board.replace_project(
        &ProjectId::new("P1"),
        tasks.iter().filter(|t| t.project.as_str() == "P1").cloned().collect(),
    );
    board.replace_project(
        &ProjectId::new("P2"),
        tasks.iter().filter(|t| t.project.as_str() == "P2").cloned().collect(),
    );
    board
}

fn state_event(id: &str, state: TaskState) -> OrchEvent {
    OrchEvent::TaskState { task: TaskId::new(id), state }
}

fn card_rows(rows: &[Row]) -> usize {
    rows.iter().filter(|r| matches!(r, Row::Card(_))).count()
}

// Acceptance 1: 1,000 tasks held; the rendered window stays within the viewport capacity (40 rows).
#[test]
fn board_holds_1000_and_renders_at_most_the_viewport() {
    let mut board = board_1000();
    board.done_expanded = true;
    assert_eq!(board.tasks().len(), 1000);
    // Viewport of 40 rows, no overscan: the window must not exceed 40 rows.
    let (rows, _) = board.window(0.0, 40.0 * state::ROW_HEIGHT, 0);
    assert!(card_rows(&rows) <= 40, "rendered {} cards", card_rows(&rows));
    assert!(card_rows(&rows) > 0);
}

// Acceptance 2: a TaskState event moves task 7 from queued to running; no other task changes.
#[test]
fn task_state_event_moves_only_that_task() {
    let mut board = board_1000();
    let before: Vec<TaskSummary> = board.tasks().to_vec();
    state::apply(&mut board, &state_event("t7", TaskState::Running));
    let after: Vec<TaskSummary> = board.tasks().to_vec();
    assert_eq!(board.get(&TaskId::new("t7")).unwrap().state, TaskState::Running);
    assert_eq!(column_of_id(&board, "t7"), Column::Running);
    for (a, b) in before.iter().zip(after.iter()) {
        if a.id.as_str() == "t7" {
            continue;
        }
        assert_eq!(a, b, "task {} changed", a.id.as_str());
    }
    assert_eq!(board.unknown_events, 0);
}

fn column_of_id(board: &TaskBoardState, id: &str) -> Column {
    card::card_view(board.get(&TaskId::new(id)).unwrap(), None).column
}

// Acceptance 3: an unknown id is ignored and counted; no stub row appears.
#[test]
fn unknown_task_event_is_counted_not_added() {
    let mut board = board_1000();
    let len = board.tasks().len();
    state::apply(&mut board, &state_event("missing", TaskState::Failed));
    assert_eq!(board.tasks().len(), len);
    assert!(board.get(&TaskId::new("missing")).is_none());
    assert_eq!(board.unknown_events, 1);
}

// Acceptance 4: review shows approve and reject; running does not.
#[test]
fn review_offers_approve_and_reject_running_does_not() {
    let review = card::actions_for(TaskState::Review);
    assert!(review.contains(&card::TaskAction::Approve));
    assert!(review.contains(&card::TaskAction::Reject));
    let running = card::actions_for(TaskState::Running);
    assert!(!running.contains(&card::TaskAction::Approve));
    assert!(!running.contains(&card::TaskAction::Reject));
}

// Acceptance 5: sandbox off sends nothing until confirmed; confirmed request carries sandbox off.
#[test]
fn sandbox_off_needs_confirmation_before_a_request() {
    let project = ProjectId::new("P1");
    let mut form = draft::DraftForm {
        title: "t".into(),
        prompt: "p".into(),
        base_branch: "main".into(),
        ..draft::DraftForm::default()
    };
    draft::set_sandbox(&mut form, SandboxPolicy::Off);
    assert_eq!(draft::submit(&form, &project), draft::Submit::ConfirmSandboxOff);
    draft::confirm_sandbox_off(&mut form);
    match draft::submit(&form, &project) {
        draft::Submit::Send(body) => {
            assert_eq!(body.sandbox, SandboxPolicy::Off);
            assert_eq!(body.ask, AskPolicy::FailClosed);
        }
        other => panic!("expected a request, got {other:?}"),
    }
}

#[test]
fn cancelling_the_sandbox_dialog_restores_required() {
    let mut form = draft::DraftForm::default();
    draft::set_sandbox(&mut form, SandboxPolicy::Off);
    draft::cancel_sandbox_off(&mut form);
    assert_eq!(form.sandbox, SandboxPolicy::Required);
    assert!(!form.sandbox_confirmed);
}

// Acceptance 6: project filter P1 keeps only P1 tasks.
#[test]
fn project_filter_keeps_only_that_project() {
    let mut board = board_1000();
    board.done_expanded = true;
    board.project_filter = Some(ProjectId::new("P1"));
    let (rows, _) = board.window(0.0, 1_000_000.0, 0);
    let visible: Vec<&TaskSummary> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Card(i) => Some(&board.tasks()[*i]),
            Row::Header(..) => None,
        })
        .collect();
    assert_eq!(visible.len(), 500);
    assert!(visible.iter().all(|t| t.project.as_str() == "P1"));
}

#[test]
fn needs_input_has_its_own_column() {
    let mut board = board_1000();
    state::apply(&mut board, &state_event("t9", TaskState::NeedsInput));
    assert_eq!(column_of_id(&board, "t9"), Column::NeedsInput);
}

#[test]
fn done_column_is_collapsed_by_default() {
    let mut board = board_1000();
    state::apply(&mut board, &state_event("t3", TaskState::Approved));
    let rows = board.rows();
    assert!(rows.contains(&Row::Header(Column::Done, 1)));
    assert_eq!(card_rows(&rows), 999);
    board.done_expanded = true;
    assert_eq!(card_rows(&board.rows()), 1000);
}

#[test]
fn unknown_cost_shows_unknown_never_zero() {
    assert_eq!(card::budget_text(None), "unknown");
    assert_eq!(card::budget_text(Some(0)), "0 micro-units");
}

#[test]
fn cost_limit_note_appears_only_with_a_limit() {
    assert!(draft::cost_stop_note(Some(1_000)).is_some());
    assert!(draft::cost_stop_note(None).is_none());
}

#[test]
fn key_generator_gives_distinct_printable_keys() {
    let mut keys = KeyGen::new(42);
    let a = keys.next_key();
    let b = keys.next_key();
    assert_ne!(a, b);
    assert!(a.bytes().all(|c| c.is_ascii_graphic()));
    let mut again = KeyGen::new(42);
    assert_eq!(again.next_key(), a);
}

#[test]
fn untrusted_title_is_kept_as_plain_text() {
    let mut task = fixture(1).remove(0);
    task.title = "<img src=x onerror=alert(1)>".to_owned();
    let view = card::card_view(&task, None);
    assert_eq!(view.title, "<img src=x onerror=alert(1)>");
}

// Acceptance 8: 60 scroll positions over 1,000 tasks; each viewport rebuild under 16 ms at p95.
#[test]
fn scroll_rebuild_p95_under_frame_budget() {
    let board = board_1000();
    let mut samples = Vec::with_capacity(60);
    for step in 0..60 {
        let scroll = f64::from(step) * 500.0;
        let start = Instant::now();
        let (rows, _) = board.window(scroll, 640.0, 4);
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        assert_ne!(rows.len(), 0);
        samples.push(elapsed);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
    println!("tasks scroll rebuild p95 = {p95:.3} ms over 60 positions");
    assert!(p95 < 16.0, "p95 {p95} ms above the 16 ms budget");
}
