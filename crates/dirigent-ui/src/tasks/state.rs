//! Pure state of the task board (P3, CO10): the tasks, their columns, the project filter, the windowed row model
//! and the fold of `OrchEvent::TaskState`. No Leptos imports, so the module is tested natively.

use std::collections::HashMap;

use dirigent_types::{OrchEvent, ProjectId, TaskId, TaskState, TaskSummary};

use crate::windowing::{self, Window};

/// Height of one board row (a column header or a card), in CSS pixels.
pub const ROW_HEIGHT: f64 = 96.0;

/// A column of the board. `Done` gathers the terminal states and is collapsed by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Draft,
    Queued,
    Running,
    NeedsInput,
    Review,
    Done,
}

/// The columns in display order.
pub const COLUMNS: [Column; 6] =
    [Column::Draft, Column::Queued, Column::Running, Column::NeedsInput, Column::Review, Column::Done];

/// The column a task state belongs to.
#[must_use]
pub const fn column_of(state: TaskState) -> Column {
    match state {
        TaskState::Draft => Column::Draft,
        TaskState::Queued => Column::Queued,
        TaskState::Running => Column::Running,
        TaskState::NeedsInput => Column::NeedsInput,
        TaskState::Review => Column::Review,
        TaskState::Approved
        | TaskState::Rejected
        | TaskState::Cancelled
        | TaskState::Failed
        | TaskState::BudgetExceeded
        | TaskState::Halted => Column::Done,
    }
}

/// One row of the board: a column header or a card (index into the task list).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// Header of a column, with the number of visible tasks in it.
    Header(Column, usize),
    /// A task card.
    Card(usize),
}

/// The board: all tasks the page loaded, the project filter and the collapsed-column choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskBoardState {
    tasks: Vec<TaskSummary>,
    index: HashMap<TaskId, usize>,
    /// Only tasks of this project are shown; `None` shows all.
    pub project_filter: Option<ProjectId>,
    /// Whether the `Done` column is expanded.
    pub done_expanded: bool,
    /// Events for tasks the board does not hold (they carry no full summary, so they are dropped).
    pub unknown_events: u64,
}

impl TaskBoardState {
    /// Replaces the tasks of `project` with `tasks`; tasks of other projects stay.
    pub fn replace_project(&mut self, project: &ProjectId, tasks: Vec<TaskSummary>) {
        self.tasks.retain(|task| &task.project != project);
        self.tasks.extend(tasks);
        self.rebuild_index();
    }

    fn rebuild_index(&mut self) {
        self.index = self.tasks.iter().enumerate().map(|(i, task)| (task.id.clone(), i)).collect();
    }

    /// The projects of the board whose tasks are (re)loaded, de-duplicated in config order. The board used
    /// to load only the first project once at mount, so tasks of every later project never appeared (and a
    /// mount before the bootstrap arrived left the board empty for good).
    #[must_use]
    pub fn projects_to_load(projects: &[ProjectId]) -> Vec<ProjectId> {
        let mut out: Vec<ProjectId> = Vec::new();
        for project in projects {
            if !out.contains(project) {
                out.push(project.clone());
            }
        }
        out
    }

    /// Why the board shows no cards, or `None` when it has tasks to show.
    #[must_use]
    pub const fn empty_hint(project_count: usize, task_count: usize) -> Option<&'static str> {
        if task_count > 0 {
            None
        } else if project_count == 0 {
            Some("No projects yet — add a project to see its tasks here.")
        } else {
            Some("No tasks in this workspace yet.")
        }
    }

    /// Every task the board holds, in load order.
    #[must_use]
    pub fn tasks(&self) -> &[TaskSummary] {
        &self.tasks
    }

    /// The task with `id`, when the board holds it.
    #[must_use]
    #[allow(dead_code)] // Read by the tests; the card view takes tasks by index.
    pub fn get(&self, id: &TaskId) -> Option<&TaskSummary> {
        self.index.get(id).map(|&i| &self.tasks[i])
    }

    /// Whether `task` passes the project filter.
    fn shown(&self, task: &TaskSummary) -> bool {
        self.project_filter.as_ref().is_none_or(|project| &task.project == project)
    }

    /// The board rows in display order: each column's header, then its cards. A collapsed `Done` column has no cards.
    #[must_use]
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for column in COLUMNS {
            let cards: Vec<usize> = self
                .tasks
                .iter()
                .enumerate()
                .filter(|(_, task)| self.shown(task) && column_of(task.state) == column)
                .map(|(i, _)| i)
                .collect();
            rows.push(Row::Header(column, cards.len()));
            if column != Column::Done || self.done_expanded {
                rows.extend(cards.into_iter().map(Row::Card));
            }
        }
        rows
    }

    /// The rows inside the viewport at `scroll_top`, with the spacer heights around them.
    #[must_use]
    pub fn window(&self, scroll_top: f64, viewport: f64, overscan: usize) -> (Vec<Row>, Window) {
        let rows = self.rows();
        let heights = vec![ROW_HEIGHT; rows.len()];
        let window = windowing::compute(&heights, scroll_top, viewport, overscan);
        let visible = rows[window.range.clone()].to_vec();
        (visible, window)
    }
}

/// Folds one orchestration event into the board. Only `TaskState` changes the board; other variants are ignored.
pub fn apply(board: &mut TaskBoardState, event: &OrchEvent) {
    if let OrchEvent::TaskState { task, state } = event {
        match board.index.get(task) {
            Some(&i) => board.tasks[i].state = *state,
            None => board.unknown_events += 1,
        }
    }
}

/// Deterministic generator of `Idempotency-Key` values: one fresh key per user action. The seed is random in the
/// browser and fixed in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyGen {
    seed: String,
    next: u64,
}

impl KeyGen {
    /// A generator for `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { seed: format!("{seed:016x}"), next: 0 }
    }

    /// The next key. Keys are printable ASCII and far below the server's length limit.
    pub fn next_key(&mut self) -> String {
        self.next += 1;
        format!("co10-{}-{:06}", self.seed, self.next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_plan_covers_every_project_not_only_the_first() {
        let p1 = ProjectId::new("p1");
        let p2 = ProjectId::new("p2");
        assert_eq!(TaskBoardState::projects_to_load(&[p1.clone(), p2.clone()]), vec![p1.clone(), p2]);
        assert_eq!(TaskBoardState::projects_to_load(&[p1.clone(), p1]), vec![ProjectId::new("p1")]);
        assert_eq!(TaskBoardState::projects_to_load(&[]), Vec::<ProjectId>::new());
    }

    #[test]
    fn empty_hint_names_the_reason_the_board_is_empty() {
        assert_eq!(
            TaskBoardState::empty_hint(0, 0),
            Some("No projects yet — add a project to see its tasks here.")
        );
        assert_eq!(TaskBoardState::empty_hint(2, 0), Some("No tasks in this workspace yet."));
        assert_eq!(TaskBoardState::empty_hint(0, 3), None);
    }

    #[test]
    fn replace_project_keeps_other_projects_tasks() {
        // The all-projects load replaces per project; tasks of other projects must survive each reload.
        let p1 = ProjectId::new("p1");
        let p2 = ProjectId::new("p2");
        let summary = |id: &str, project: &ProjectId| TaskSummary {
            id: TaskId::new(id),
            project: project.clone(),
            title: id.to_owned(),
            state: TaskState::Draft,
            updated_at_ms: 0,
        };
        let mut board = TaskBoardState::default();
        board.replace_project(&p1, vec![summary("t1", &p1)]);
        board.replace_project(&p2, vec![summary("t2", &p2)]);
        assert_eq!(board.tasks().len(), 2);
        board.replace_project(&p1, vec![]);
        assert_eq!(board.tasks().len(), 1);
        assert_eq!(board.tasks()[0].id, TaskId::new("t2"));
    }
}
