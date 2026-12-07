//! The orchestration audit log: an append-only table of who did what to which subject. Entries carry identifiers and
//! small facts only; the log never holds prompts, agent output, tokens or absolute paths.

use dirigent_types::Actor;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::now_ms;
use crate::error::StoreError;
use crate::sessions::snake;
use crate::store::Store;

/// Payload keys that must never reach the audit log (compared case-insensitively, at any depth).
const FORBIDDEN_KEYS: &[&str] = &["prompt", "output", "token", "secret", "password"];

/// What happened. The wire form is `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditAction {
    /// A delegation or task was created.
    Created,
    /// A parent session started a delegation.
    Delegated,
    /// An agent asked a question that needs a human.
    Asked,
    /// The question was answered.
    Answered,
    /// The question was dismissed without an answer.
    Dismissed,
    /// The question was answered with its explicit default.
    Defaulted,
    /// A budget limit stopped a run.
    BudgetExceeded,
    /// The global halt was engaged.
    Halted,
    /// The global halt was released.
    Released,
    /// The user approved a task.
    Approved,
    /// The user rejected a task.
    Rejected,
    /// The user set a run to run on the host without the sandbox.
    SandboxDisabled,
    /// A run ended with an error.
    Failed,
    /// A run was interrupted, for example by a restart.
    Interrupted,
    /// A delegation was stopped by the user, the parent session, a budget or the halt.
    Stopped,
    /// A tool of the voice companion ran (P5 PFM5); the payload names the tool and carries `source = "voice"`.
    VoiceTool,
}

/// Handle on the audit log of a [`Store`]. Obtain it with [`Store::orch_audit`].
#[derive(Debug, Clone, Copy)]
pub struct OrchAudit<'a> {
    store: &'a Store,
}

impl Store {
    /// The orchestration audit log of this store.
    #[must_use]
    pub fn orch_audit(&self) -> OrchAudit<'_> {
        OrchAudit { store: self }
    }
}

impl OrchAudit<'_> {
    /// Appends one entry and returns its sequence number (1 for the first entry, then 2, 3, ...).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Rejected`] if the payload has a key named `prompt`, `output`, `token`, `secret` or
    /// `password` at any depth, and nothing is written. Fails if the database cannot be written.
    pub fn record(
        &self,
        actor: Actor,
        action: AuditAction,
        subject: &str,
        payload: &Value,
    ) -> Result<u64, StoreError> {
        let conn = self.store.conn()?;
        write_entry(&conn, actor, action, subject, payload)
    }
}

/// Appends one entry on an open connection. Shared by [`OrchAudit::record`] and the task writers, so a task row and its
/// audit entry can be written under one connection lock.
pub(crate) fn write_entry(
    conn: &Connection,
    actor: Actor,
    action: AuditAction,
    subject: &str,
    payload: &Value,
) -> Result<u64, StoreError> {
    reject_forbidden_keys(payload)?;
    let (actor_kind, actor_id) = match actor {
        Actor::User(user) => ("user", user.as_str().to_owned()),
        Actor::Session(session) => ("session", session.as_str().to_owned()),
        Actor::System => ("system", String::new()),
    };
    conn.prepare_cached(
        "INSERT INTO orch_audit (at, actor_kind, actor_id, action, subject_id, payload_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![now_ms(), actor_kind, actor_id, snake(&action)?, subject, payload.to_string()])?;
    // SQLite assigns positive rowids, so the conversion cannot fail in practice.
    Ok(u64::try_from(conn.last_insert_rowid()).unwrap_or(0))
}

/// Fails if any object key in `value`, at any depth, is one of [`FORBIDDEN_KEYS`].
fn reject_forbidden_keys(value: &Value) -> Result<(), StoreError> {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let lower = key.to_ascii_lowercase();
                if FORBIDDEN_KEYS.contains(&lower.as_str()) {
                    return Err(StoreError::Rejected(format!("audit payload key `{key}` is not allowed")));
                }
                reject_forbidden_keys(inner)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(reject_forbidden_keys),
        _ => Ok(()),
    }
}
