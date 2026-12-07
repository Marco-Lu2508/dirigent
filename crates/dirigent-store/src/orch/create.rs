//! Task creation from a forge item (P4, PI14): the minimal insert of a task row with its `source`, the de-duplication
//! lookup by source, and the audit entry of the creation. Only the tables of migrations 0005 and 0008 are used.

use dirigent_types::{Actor, ForgeId, ForgeItemKind, ForgeSource, ProjectId, TaskBudget, TaskId, TaskState};
use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::audit::{AuditAction, write_entry};
use super::now_ms;
use crate::error::StoreError;
use crate::sessions::snake;
use crate::store::Store;

/// What a new task is made of. A task made from a forge item has no prompt text: the column `prompt` keeps its default
/// (the empty string), so `run` refuses it until a prompt exists. Only the prompt hash is a field here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTask {
    /// The project the task belongs to; the caller checks that it exists.
    pub project: ProjectId,
    /// Title shown on the card.
    pub title: String,
    /// Hash of the instruction text (a hex string chosen by the caller).
    pub prompt_hash: String,
    /// Branch the task is based on.
    pub base_branch: String,
    /// The forge item the task was made of.
    pub source: ForgeSource,
}

/// Creates a task row in its first state and writes its audit entry. Returns the new id.
///
/// # Errors
///
/// Returns [`StoreError::Conflict`] when a task with the same source already exists (the caller de-duplicates first, so
/// this is a guard against a race), or a database error if the row cannot be written.
pub fn insert_task(
    store: &Store,
    actor: &Actor,
    task: &NewTask,
    initial: TaskState,
) -> Result<TaskId, StoreError> {
    insert_task_with_prompt(store, actor, task, initial, "")
}

/// Like [`insert_task`], with the instruction text of the task (at most [`super::MAX_PROMPT_BYTES`] bytes). `run`
/// refuses a task whose prompt is empty, so a task made from a forge item needs this one to be runnable.
///
/// # Errors
///
/// As [`insert_task`], and [`StoreError::Rejected`] for a prompt that is too long.
pub fn insert_task_with_prompt(
    store: &Store,
    actor: &Actor,
    task: &NewTask,
    initial: TaskState,
    prompt: &str,
) -> Result<TaskId, StoreError> {
    if prompt.len() > super::MAX_PROMPT_BYTES {
        return Err(StoreError::Rejected("the task prompt is too long".to_owned()));
    }
    let id = TaskId::new(uuid::Uuid::new_v4().to_string());
    let source = serde_json::to_string(&task.source)?;
    let now = now_ms();
    let budget = serde_json::to_string(&TaskBudget::default())?;
    let sandbox = snake(&dirigent_types::SandboxPolicy::default())?;
    let ask = snake(&dirigent_types::AskPolicy::FailClosed)?;
    let mut conn = store.conn()?;
    let tx = conn.transaction()?;
    let existing: Option<String> = tx
        .prepare_cached("SELECT id FROM tasks WHERE source = ?1 LIMIT 1")?
        .query_row([source.as_str()], |row| row.get(0))
        .optional()?;
    if existing.is_some() {
        return Err(StoreError::Conflict("a task of this forge item exists".to_owned()));
    }
    tx.prepare_cached(
        "INSERT INTO tasks (id, project, title, prompt_hash, base_branch, state, budget_json, ask, sandbox,
                            created_at, updated_at, source, prompt)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11, ?12)",
    )?
    .execute(params![
        id.as_str(),
        task.project.as_str(),
        task.title,
        task.prompt_hash,
        task.base_branch,
        snake(&initial)?,
        budget,
        ask,
        sandbox,
        now,
        source,
        prompt,
    ])?;
    let payload = json!({ "project": task.project.as_str(), "source_kind": snake(&task.source.kind)?,
                          "source_number": task.source.number });
    write_entry(&tx, actor.clone(), AuditAction::Created, id.as_str(), &payload)?;
    tx.commit()?;
    Ok(id)
}

/// The title of a task as stored, or `None` when the task does not exist.
///
/// # Errors
///
/// Fails if the database cannot be read.
pub fn task_title(store: &Store, id: &TaskId) -> Result<Option<String>, StoreError> {
    let conn = store.conn()?;
    let title = conn
        .prepare_cached("SELECT title FROM tasks WHERE id = ?1")?
        .query_row([id.as_str()], |row| row.get(0))
        .optional()?;
    Ok(title)
}

/// The task made of a forge item, if one exists: the de-duplication key is `(forge, kind, number)`.
///
/// # Errors
///
/// Fails if the database cannot be read or a stored source is not valid JSON.
pub fn task_by_source(
    store: &Store,
    forge: &ForgeId,
    kind: ForgeItemKind,
    number: u64,
) -> Result<Option<TaskId>, StoreError> {
    let conn = store.conn()?;
    let rows: Vec<(String, String)> = conn
        .prepare_cached("SELECT id, source FROM tasks WHERE source IS NOT NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, text) in rows {
        let source: ForgeSource = serde_json::from_str(&text)?;
        if source.forge == *forge && source.kind == kind && source.number == number {
            return Ok(Some(TaskId::new(id)));
        }
    }
    Ok(None)
}

/// The state a task is in, if the task exists.
///
/// # Errors
///
/// Fails if the database cannot be read or the stored state is not a known state.
pub fn task_state(store: &Store, id: &TaskId) -> Result<Option<TaskState>, StoreError> {
    let conn = store.conn()?;
    let raw: Option<String> = conn
        .prepare_cached("SELECT state FROM tasks WHERE id = ?1")?
        .query_row([id.as_str()], |row| row.get(0))
        .optional()?;
    match raw {
        None => Ok(None),
        Some(text) => Ok(Some(serde_json::from_value(serde_json::Value::String(text))?)),
    }
}

/// The forge item a task was made of, if the task exists and has one.
///
/// # Errors
///
/// Fails if the database cannot be read or the stored source is not valid JSON.
pub fn task_source(store: &Store, id: &TaskId) -> Result<Option<ForgeSource>, StoreError> {
    let conn = store.conn()?;
    let raw: Option<Option<String>> = conn
        .prepare_cached("SELECT source FROM tasks WHERE id = ?1")?
        .query_row([id.as_str()], |row| row.get::<_, Option<String>>(0))
        .optional()?;
    match raw.flatten() {
        None => Ok(None),
        Some(text) => Ok(Some(serde_json::from_str(&text)?)),
    }
}

/// Number of task rows in the store.
///
/// # Errors
///
/// Fails if the database cannot be read.
pub fn task_count(store: &Store) -> Result<usize, StoreError> {
    let conn = store.conn()?;
    let count: i64 = conn.prepare_cached("SELECT COUNT(*) FROM tasks")?.query_row([], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or(0))
}
