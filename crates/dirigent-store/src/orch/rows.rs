//! Reads and writes of the orchestration tables: task and delegation states, the active runs and the global halt.

use dirigent_types::{DelegationId, SessionId, SessionState, TaskId, TaskState, UserId};
use rusqlite::{OptionalExtension, params};

use super::now_ms;
use crate::error::StoreError;
use crate::sessions::snake;
use crate::store::Store;

/// A session that is running now: a task run (`task` set) or a delegation (`task` is `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveRun {
    /// The running session.
    pub session: SessionId,
    /// The task the session belongs to, if it is a task run.
    pub task: Option<TaskId>,
}

/// The global halt as last saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HaltRecord {
    /// `true` while the halt is engaged.
    pub engaged: bool,
    /// The user who last changed the halt.
    pub by: UserId,
    /// When it was last changed, milliseconds since the Unix epoch.
    pub at_ms: i64,
}

/// Orchestration reads and writes of a [`Store`]. Obtain it with [`Store::orch`].
#[derive(Debug, Clone, Copy)]
pub struct OrchStore<'a> {
    pub(super) store: &'a Store,
}

impl Store {
    /// The orchestration tables of this store.
    #[must_use]
    pub fn orch(&self) -> OrchStore<'_> {
        OrchStore { store: self }
    }
}

/// Turns an update that matched no row into [`StoreError::NotFound`].
fn require_row(changed: usize, kind: &str, id: &str) -> Result<(), StoreError> {
    if changed == 0 { Err(StoreError::NotFound(format!("{kind} {id}"))) } else { Ok(()) }
}

impl OrchStore<'_> {
    /// Stores the state of a task and its update time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the task does not exist, or a database error if it cannot be written.
    pub fn set_task_state(&self, id: &TaskId, state: TaskState) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached("UPDATE tasks SET state = ?1, updated_at = ?2 WHERE id = ?3")?
            .execute(params![snake(&state)?, now_ms(), id.as_str()])?;
        require_row(changed, "task", id.as_str())
    }

    /// Stores the state of a delegation's child session as JSON.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the delegation does not exist, or a database error if it cannot be written.
    pub fn set_delegation_state(&self, id: &DelegationId, state: &SessionState) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached("UPDATE delegations SET state = ?1 WHERE id = ?2")?
            .execute(params![serde_json::to_string(state)?, id.as_str()])?;
        require_row(changed, "delegation", id.as_str())
    }

    /// Every session that is running now: task runs, delegations that have started and not ended, and
    /// automation fires (`sched_runs`) that recorded the session they run in.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn list_active_runs(&self) -> Result<Vec<ActiveRun>, StoreError> {
        let conn = self.store.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT session_id, task_id FROM task_runs WHERE ended_at IS NULL AND session_id IS NOT NULL
             UNION ALL
             SELECT child_session_id, NULL FROM delegations WHERE ended_at IS NULL AND child_session_id IS NOT NULL
             UNION ALL
             SELECT session_id, NULL FROM sched_runs WHERE state = 'running' AND session_id IS NOT NULL
             ORDER BY 1",
        )?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(session, task)| ActiveRun {
                session: SessionId::new(session),
                task: task.map(TaskId::new),
            })
            .collect())
    }

    /// The global halt, or `None` if it was never changed.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn load_halt(&self) -> Result<Option<HaltRecord>, StoreError> {
        let conn = self.store.conn()?;
        let raw = conn
            .prepare_cached("SELECT engaged, by, at FROM orch_halt WHERE id = 1")?
            .query_row([], |row| {
                Ok((row.get::<_, bool>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?))
            })
            .optional()?;
        Ok(raw.map(|(engaged, by, at_ms)| HaltRecord { engaged, by: UserId::new(by), at_ms }))
    }

    /// Engages or releases the global halt, recording the user and the time.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn save_halt(&self, engaged: bool, by: &UserId) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        conn.prepare_cached(
            "INSERT INTO orch_halt (id, engaged, by, at) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET engaged = excluded.engaged, by = excluded.by, at = excluded.at",
        )?
        .execute(params![engaged, by.as_str(), now_ms()])?;
        Ok(())
    }
}
