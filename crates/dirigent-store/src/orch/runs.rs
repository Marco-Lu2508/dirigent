//! Task run rows (CO6): one row per run of a task with its worktree, branch and base commit. A row is written before
//! the worktree exists, so a crash always leaves a row that names what may be on disk.

use dirigent_types::{SessionId, TaskId, TaskRunId};
use rusqlite::{OptionalExtension, Row, params};

use super::rows::OrchStore;
use crate::error::StoreError;

/// What a new run row is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTaskRun {
    /// The run.
    pub id: TaskRunId,
    /// The task it belongs to.
    pub task: TaskId,
    /// Absolute path of the worktree the run will use.
    pub worktree_path: String,
    /// Branch of the worktree.
    pub branch: String,
    /// Commit the branch starts from.
    pub base_commit: String,
    /// Start time from the injected clock, milliseconds.
    pub started_at_ms: i64,
}

/// A run row as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRunRow {
    /// The run.
    pub id: TaskRunId,
    /// The task it belongs to.
    pub task: TaskId,
    /// The session of the run, once it exists.
    pub session: Option<SessionId>,
    /// Absolute path of the worktree.
    pub worktree_path: String,
    /// Branch of the worktree.
    pub branch: String,
    /// Commit the branch starts from.
    pub base_commit: String,
    /// Start time, milliseconds.
    pub started_at_ms: i64,
    /// End time; `None` while the run is unfinished.
    pub ended_at_ms: Option<i64>,
    /// How the run ended (`finished`, `failed`, `interrupted`, ...); `None` while unfinished.
    pub outcome: Option<String>,
}

const RUN_COLUMNS: &str =
    "id, task_id, session_id, worktree_path, branch, base_commit, started_at, ended_at, outcome";

fn map_run(row: &Row<'_>) -> rusqlite::Result<TaskRunRow> {
    Ok(TaskRunRow {
        id: TaskRunId::new(row.get::<_, String>(0)?),
        task: TaskId::new(row.get::<_, String>(1)?),
        session: row.get::<_, Option<String>>(2)?.map(SessionId::new),
        worktree_path: row.get(3)?,
        branch: row.get(4)?,
        base_commit: row.get(5)?,
        started_at_ms: row.get(6)?,
        ended_at_ms: row.get(7)?,
        outcome: row.get(8)?,
    })
}

impl OrchStore<'_> {
    /// Inserts a run row without a session.
    ///
    /// # Errors
    ///
    /// A database error (also when the task does not exist).
    pub fn insert_task_run(&self, run: &NewTaskRun) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        conn.prepare_cached(
            "INSERT INTO task_runs (id, task_id, worktree_path, branch, base_commit, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            run.id.as_str(),
            run.task.as_str(),
            run.worktree_path,
            run.branch,
            run.base_commit,
            run.started_at_ms
        ])?;
        Ok(())
    }

    /// Records the session of a run.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] for an unknown run, or a database error (also when the session does not exist).
    pub fn set_run_session(&self, run: &TaskRunId, session: &SessionId) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached("UPDATE task_runs SET session_id = ?1 WHERE id = ?2")?
            .execute(params![session.as_str(), run.as_str()])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("task run {}", run.as_str())));
        }
        Ok(())
    }

    /// Ends a run with `outcome`. Returns `false` when the run was already ended or does not exist: a run ends once.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn end_task_run(&self, run: &TaskRunId, outcome: &str, at_ms: i64) -> Result<bool, StoreError> {
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached(
                "UPDATE task_runs SET ended_at = ?1, outcome = ?2 WHERE id = ?3 AND ended_at IS NULL",
            )?
            .execute(params![at_ms, outcome, run.as_str()])?;
        Ok(changed > 0)
    }

    /// One run row, or `None`.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn task_run(&self, run: &TaskRunId) -> Result<Option<TaskRunRow>, StoreError> {
        let conn = self.store.conn()?;
        let sql = format!("SELECT {RUN_COLUMNS} FROM task_runs WHERE id = ?1");
        Ok(conn.prepare_cached(&sql)?.query_row([run.as_str()], map_run).optional()?)
    }

    /// The newest run of a task, or `None` when it never ran.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn latest_task_run(&self, task: &TaskId) -> Result<Option<TaskRunRow>, StoreError> {
        let conn = self.store.conn()?;
        let sql = format!(
            "SELECT {RUN_COLUMNS} FROM task_runs WHERE task_id = ?1 ORDER BY started_at DESC, rowid DESC LIMIT 1"
        );
        Ok(conn.prepare_cached(&sql)?.query_row([task.as_str()], map_run).optional()?)
    }

    /// Every run of a task, oldest first.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn task_runs_of(&self, task: &TaskId) -> Result<Vec<TaskRunRow>, StoreError> {
        let conn = self.store.conn()?;
        let sql =
            format!("SELECT {RUN_COLUMNS} FROM task_runs WHERE task_id = ?1 ORDER BY started_at, rowid");
        let mut stmt = conn.prepare_cached(&sql)?;
        Ok(stmt.query_map([task.as_str()], map_run)?.collect::<Result<Vec<_>, _>>()?)
    }

    /// Every run without an end time, oldest first: the runs a crash may have left.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn open_task_runs(&self) -> Result<Vec<TaskRunRow>, StoreError> {
        let conn = self.store.conn()?;
        let sql =
            format!("SELECT {RUN_COLUMNS} FROM task_runs WHERE ended_at IS NULL ORDER BY started_at, rowid");
        let mut stmt = conn.prepare_cached(&sql)?;
        Ok(stmt.query_map([], map_run)?.collect::<Result<Vec<_>, _>>()?)
    }
}
