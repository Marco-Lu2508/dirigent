//! Delegation rows (CO3): insert with its `delegated` audit entry, attach the child session, end exactly once, read back.
//! A row ends at most once: [`OrchStore::end_delegation`] refuses a second end with [`StoreError::Conflict`], so two
//! racing terminal causes cannot both win at the database either.

use dirigent_types::{Actor, AskPolicy, DelegationId, SandboxPolicy, SessionId, SessionState, TaskBudget};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use super::audit::{AuditAction, write_entry};
use super::now_ms;
use super::rows::OrchStore;
use crate::error::StoreError;
use crate::sessions::{parse_snake, snake};

/// What a new delegation row is made of. The prompt is never stored: only its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDelegation {
    /// The delegation.
    pub id: DelegationId,
    /// The session that delegates; the caller checks that it exists.
    pub parent: SessionId,
    /// The agent the child runs.
    pub target_agent: String,
    /// Hash of the instruction text (a hex string chosen by the caller).
    pub prompt_hash: String,
    /// Limits of the child.
    pub budget: TaskBudget,
    /// What happens when the child asks a question.
    pub ask: AskPolicy,
    /// Whether the child runs in the sandbox.
    pub sandbox: SandboxPolicy,
}

/// A delegation row as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationRow {
    /// The delegation.
    pub id: DelegationId,
    /// The session that delegates.
    pub parent: SessionId,
    /// The child session, once it exists.
    pub child: Option<SessionId>,
    /// The agent the child runs.
    pub target_agent: String,
    /// State of the child session.
    pub state: SessionState,
    /// When the row was created, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// When the delegation ended; `None` while it runs.
    pub ended_at_ms: Option<i64>,
    /// Limits of the child.
    pub budget: TaskBudget,
    /// What happens when the child asks a question.
    pub ask: AskPolicy,
    /// Whether the child runs in the sandbox.
    pub sandbox: SandboxPolicy,
}

impl OrchStore<'_> {
    /// Inserts a delegation row in state `running` and its audit entry (`actor`, action `delegated`) in one
    /// transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Rejected`] for a forbidden payload key, or a database error (also when the parent session
    /// does not exist).
    pub fn insert_delegation(
        &self,
        row: &NewDelegation,
        actor: Actor,
        payload: &Value,
    ) -> Result<(), StoreError> {
        let mut conn = self.store.conn()?;
        let tx = conn.transaction()?;
        tx.prepare_cached(
            "INSERT INTO delegations (id, parent_session_id, target_agent, prompt_hash, state, budget_json, ask,
                                      sandbox, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?
        .execute(params![
            row.id.as_str(),
            row.parent.as_str(),
            row.target_agent,
            row.prompt_hash,
            serde_json::to_string(&SessionState::Running)?,
            serde_json::to_string(&row.budget)?,
            snake(&row.ask)?,
            snake(&row.sandbox)?,
            now_ms(),
        ])?;
        write_entry(&tx, actor, AuditAction::Delegated, row.id.as_str(), payload)?;
        tx.commit()?;
        Ok(())
    }

    /// Records the child session of a delegation.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the delegation does not exist, or a database error (also when the child
    /// session row does not exist).
    pub fn set_delegation_child(&self, id: &DelegationId, child: &SessionId) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached("UPDATE delegations SET child_session_id = ?1 WHERE id = ?2")?
            .execute(params![child.as_str(), id.as_str()])?;
        if changed == 0 { Err(StoreError::NotFound(format!("delegation {}", id.as_str()))) } else { Ok(()) }
    }

    /// Ends a delegation: stores its final `state` and the end time, and writes `audit` (when given) in the same
    /// transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if the delegation already ended, [`StoreError::NotFound`] if it does not
    /// exist, [`StoreError::Rejected`] for a forbidden payload key.
    pub fn end_delegation(
        &self,
        id: &DelegationId,
        state: &SessionState,
        audit: Option<(Actor, AuditAction, &Value)>,
    ) -> Result<(), StoreError> {
        let mut conn = self.store.conn()?;
        let tx = conn.transaction()?;
        let changed = tx
            .prepare_cached(
                "UPDATE delegations SET state = ?1, ended_at = ?2 WHERE id = ?3 AND ended_at IS NULL",
            )?
            .execute(params![serde_json::to_string(state)?, now_ms(), id.as_str()])?;
        if changed == 0 {
            let exists: Option<i64> = tx
                .prepare_cached("SELECT 1 FROM delegations WHERE id = ?1")?
                .query_row([id.as_str()], |r| r.get(0))
                .optional()?;
            return Err(match exists {
                Some(_) => StoreError::Conflict(format!("delegation {} already ended", id.as_str())),
                None => StoreError::NotFound(format!("delegation {}", id.as_str())),
            });
        }
        if let Some((actor, action, payload)) = audit {
            write_entry(&tx, actor, action, id.as_str(), payload)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Reads one delegation row.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored value does not parse.
    pub fn delegation_row(&self, id: &DelegationId) -> Result<Option<DelegationRow>, StoreError> {
        type Raw = (String, Option<String>, String, String, i64, Option<i64>, String, String, String);
        let conn = self.store.conn()?;
        let raw: Option<Raw> = conn
            .prepare_cached(
                "SELECT parent_session_id, child_session_id, target_agent, state, created_at, ended_at, budget_json,
                        ask, sandbox FROM delegations WHERE id = ?1",
            )?
            .query_row([id.as_str()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
            })
            .optional()?;
        raw.map(|fields| delegation_row(id.clone(), fields)).transpose()
    }

    /// Every delegation that has not ended, oldest first. Used by the start-up reconciliation: rows a dead
    /// process left `running` are ended there instead of staying open forever.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored value does not parse.
    pub fn open_delegations(&self) -> Result<Vec<DelegationRow>, StoreError> {
        type Fields = (String, Option<String>, String, String, i64, Option<i64>, String, String, String);
        let conn = self.store.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, parent_session_id, child_session_id, target_agent, state, created_at, ended_at, budget_json,
                    ask, sandbox FROM delegations WHERE ended_at IS NULL ORDER BY created_at, id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ),
                ))
            })?
            .collect::<Result<Vec<(String, Fields)>, _>>()?;
        rows.into_iter()
            .map(|(id, fields)| delegation_row(DelegationId::new(id), fields))
            .collect::<Result<Vec<_>, StoreError>>()
    }
}

/// Builds a [`DelegationRow`] from its raw columns.
fn delegation_row(
    id: DelegationId,
    (parent, child, target_agent, state, created, ended, budget, ask, sandbox): (
        String,
        Option<String>,
        String,
        String,
        i64,
        Option<i64>,
        String,
        String,
        String,
    ),
) -> Result<DelegationRow, StoreError> {
    Ok(DelegationRow {
        id,
        parent: SessionId::new(parent),
        child: child.map(SessionId::new),
        target_agent,
        state: serde_json::from_str(&state)?,
        created_at_ms: created,
        ended_at_ms: ended,
        budget: serde_json::from_str(&budget)?,
        ask: parse_snake(&ask)?,
        sandbox: parse_snake(&sandbox)?,
    })
}
