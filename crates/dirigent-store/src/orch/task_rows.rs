//! Task rows of the task service (CO6): a task made of a user's draft, the read of one row, the compare-and-set of its
//! state and the lookup by state. The prompt is stored (bounded, migration 0012) so a run can start after a restart; the
//! audit log never holds it.

use dirigent_types::{
    Actor, AskPolicy, ProjectId, SandboxPolicy, TaskBudget, TaskId, TaskState, TaskSummary,
};
use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::audit::{AuditAction, write_entry};
use super::rows::OrchStore;
use crate::error::StoreError;
use crate::sessions::{parse_snake, snake};

/// Longest task prompt the store keeps, in bytes.
pub const MAX_PROMPT_BYTES: usize = 32 * 1024;

/// What a new task is made of when a user (or a session) drafts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDraftTask {
    /// The project the task belongs to; the caller checks that it exists.
    pub project: ProjectId,
    /// Title shown on the card.
    pub title: String,
    /// Hash of the instruction text (a hex string chosen by the caller).
    pub prompt_hash: String,
    /// The instruction text, at most [`MAX_PROMPT_BYTES`] bytes.
    pub prompt: String,
    /// Branch the task is based on.
    pub base_branch: String,
    /// Limits of a run.
    pub budget: TaskBudget,
    /// What happens when the agent asks a question.
    pub ask: AskPolicy,
    /// Whether runs use the sandbox.
    pub sandbox: SandboxPolicy,
}

/// Most tasks one listing returns.
pub const MAX_LISTED_TASKS: i64 = 500;

/// A task row as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    /// The project the task belongs to.
    pub project: ProjectId,
    /// Title shown on the card.
    pub title: String,
    /// Hash of the instruction text.
    pub prompt_hash: String,
    /// The instruction text; empty for a task made before migration 0012 or from a forge item.
    pub prompt: String,
    /// Branch the task is based on.
    pub base_branch: String,
    /// Current state.
    pub state: TaskState,
    /// Limits of a run.
    pub budget: TaskBudget,
    /// What happens when the agent asks a question.
    pub ask: AskPolicy,
    /// Whether runs use the sandbox.
    pub sandbox: SandboxPolicy,
}

impl OrchStore<'_> {
    /// Inserts a task in state `draft` with its `created` audit entry (and `sandbox_disabled` when the sandbox is
    /// `off`) in one transaction, and returns the new id.
    ///
    /// # Errors
    ///
    /// A database error (also when the project does not exist), or [`StoreError::Rejected`] for a forbidden audit key
    /// or a prompt longer than [`MAX_PROMPT_BYTES`].
    pub fn insert_draft_task(
        &self,
        task: &NewDraftTask,
        actor: &Actor,
        now_ms: i64,
    ) -> Result<TaskId, StoreError> {
        if task.prompt.len() > MAX_PROMPT_BYTES {
            return Err(StoreError::Rejected(format!(
                "the task prompt is longer than {MAX_PROMPT_BYTES} bytes"
            )));
        }
        let id = TaskId::new(uuid::Uuid::new_v4().to_string());
        let mut conn = self.store.conn()?;
        let tx = conn.transaction()?;
        tx.prepare_cached(
            "INSERT INTO tasks (id, project, title, prompt_hash, base_branch, state, budget_json, ask, sandbox,
                                created_at, updated_at, prompt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11)",
        )?
        .execute(params![
            id.as_str(),
            task.project.as_str(),
            task.title,
            task.prompt_hash,
            task.base_branch,
            snake(&TaskState::Draft)?,
            serde_json::to_string(&task.budget)?,
            snake(&task.ask)?,
            snake(&task.sandbox)?,
            now_ms,
            task.prompt,
        ])?;
        let payload = json!({ "project": task.project.as_str() });
        write_entry(&tx, actor.clone(), AuditAction::Created, id.as_str(), &payload)?;
        if task.sandbox == SandboxPolicy::Off {
            let payload = json!({ "task": id.as_str() });
            write_entry(&tx, actor.clone(), AuditAction::SandboxDisabled, id.as_str(), &payload)?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// One task row, or `None` when the task does not exist.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored value is not valid.
    pub fn task_row(&self, id: &TaskId) -> Result<Option<TaskRow>, StoreError> {
        let conn = self.store.conn()?;
        let raw = conn
            .prepare_cached(
                "SELECT project, title, prompt_hash, base_branch, state, budget_json, ask, sandbox, prompt
                 FROM tasks WHERE id = ?1",
            )?
            .query_row([id.as_str()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                ))
            })
            .optional()?;
        let Some((project, title, prompt_hash, base_branch, state, budget, ask, sandbox, prompt)) = raw
        else {
            return Ok(None);
        };
        Ok(Some(TaskRow {
            project: ProjectId::new(project),
            title,
            prompt_hash,
            prompt,
            base_branch,
            state: parse_snake(&state)?,
            budget: serde_json::from_str(&budget)?,
            ask: parse_snake(&ask)?,
            sandbox: parse_snake(&sandbox)?,
        }))
    }

    /// Moves a task from `from` to `to` only if it is in `from` now. Returns whether it moved; two callers racing for
    /// the same transition cannot both win.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn swap_task_state(&self, id: &TaskId, from: TaskState, to: TaskState) -> Result<bool, StoreError> {
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached("UPDATE tasks SET state = ?1, updated_at = ?2 WHERE id = ?3 AND state = ?4")?
            .execute(params![snake(&to)?, super::now_ms(), id.as_str(), snake(&from)?])?;
        Ok(changed > 0)
    }

    /// The ids of the tasks in `state`, oldest first.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn task_ids_in_state(&self, state: TaskState) -> Result<Vec<TaskId>, StoreError> {
        let conn = self.store.conn()?;
        let mut stmt =
            conn.prepare_cached("SELECT id FROM tasks WHERE state = ?1 ORDER BY created_at, id")?;
        let ids = stmt
            .query_map([snake(&state)?], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids.into_iter().map(TaskId::new).collect())
    }

    /// The tasks of a project, newest update first, at most [`MAX_LISTED_TASKS`].
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored state is not valid.
    pub fn list_tasks(&self, project: &ProjectId) -> Result<Vec<TaskSummary>, StoreError> {
        let conn = self.store.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, title, state, updated_at FROM tasks WHERE project = ?1
             ORDER BY updated_at DESC, id LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![project.as_str(), MAX_LISTED_TASKS], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, title, state, updated_at_ms)| {
                Ok(TaskSummary {
                    id: TaskId::new(id),
                    project: project.clone(),
                    title,
                    state: parse_snake(&state)?,
                    updated_at_ms,
                })
            })
            .collect()
    }
}
