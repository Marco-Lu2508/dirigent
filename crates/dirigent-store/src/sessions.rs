//! Session rows: creation, state and title changes, listing and deletion.

use dirigent_types::{AgentId, SessionId, SessionInfo, SessionState};
use rusqlite::{OptionalExtension, params};

use crate::error::StoreError;
use crate::store::Store;

/// Column list shared by every session query, in the order [`RawSession::into_info`] reads them.
const SESSION_COLUMNS: &str = "id, agent_id, title, cwd, state, created_at_ms, updated_at_ms";

/// A session row before its JSON state is decoded.
struct RawSession {
    id: String,
    agent_id: String,
    title: String,
    cwd: String,
    state: String,
    created_at_ms: i64,
    updated_at_ms: i64,
}

impl RawSession {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            agent_id: row.get(1)?,
            title: row.get(2)?,
            cwd: row.get(3)?,
            state: row.get(4)?,
            created_at_ms: row.get(5)?,
            updated_at_ms: row.get(6)?,
        })
    }

    fn into_info(self) -> Result<SessionInfo, StoreError> {
        Ok(SessionInfo {
            id: SessionId::new(self.id),
            agent_id: AgentId::new(self.agent_id),
            title: self.title,
            cwd: self.cwd,
            state: serde_json::from_str(&self.state)?,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            // The P0 schema has no columns for these; migration 0002 (CV-02) adds them.
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        })
    }
}

/// The serde tag of a state (`"starting"`, `"awaiting_permission"`, ...), stored in its own indexed column.
fn state_kind(state: &SessionState) -> Result<String, StoreError> {
    let value = serde_json::to_value(state)?;
    Ok(value.get("state").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned())
}

impl Store {
    /// Inserts a new session. Its events are added later with [`Store::append_events`].
    ///
    /// # Errors
    ///
    /// Fails if the id already exists or the database cannot be written.
    pub fn insert_session(&self, info: &SessionInfo) -> Result<(), StoreError> {
        let state = serde_json::to_string(&info.state)?;
        let kind = state_kind(&info.state)?;
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?
        .execute(params![
            info.id.as_str(),
            info.agent_id.as_str(),
            info.title,
            info.cwd,
            state,
            kind,
            info.created_at_ms,
            info.updated_at_ms,
        ])?;
        Ok(())
    }

    /// Stores a new lifecycle state and its update time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn update_session_state(
        &self,
        id: &SessionId,
        state: &SessionState,
        updated_at_ms: i64,
    ) -> Result<(), StoreError> {
        let json = serde_json::to_string(state)?;
        let kind = state_kind(state)?;
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached(
                "UPDATE sessions SET state = ?1, state_kind = ?2, updated_at_ms = ?3 WHERE id = ?4",
            )?
            .execute(params![json, kind, updated_at_ms, id.as_str()])?;
        require_found(changed, id)
    }

    /// Changes a session's title and its update time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn rename_session(&self, id: &SessionId, title: &str, updated_at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET title = ?1, updated_at_ms = ?2 WHERE id = ?3")?
            .execute(params![title, updated_at_ms, id.as_str()])?;
        require_found(changed, id)
    }

    /// Returns one session, or `None` if it does not exist.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored state is not valid JSON.
    pub fn get_session(&self, id: &SessionId) -> Result<Option<SessionInfo>, StoreError> {
        let conn = self.conn()?;
        let raw = conn
            .prepare_cached(&format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?1"))?
            .query_row([id.as_str()], RawSession::from_row)
            .optional()?;
        raw.map(RawSession::into_info).transpose()
    }

    /// Returns every session, most recently updated first.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored state is not valid JSON.
    pub fn list_sessions(&self) -> Result<Vec<SessionInfo>, StoreError> {
        let conn = self.conn()?;
        let rows = conn
            .prepare_cached(&format!(
                "SELECT {SESSION_COLUMNS} FROM sessions ORDER BY updated_at_ms DESC, id ASC"
            ))?
            .query_map([], RawSession::from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().map(RawSession::into_info).collect()
    }

    /// Deletes a session and, through the foreign key, all of its events. Deleting a missing session is not an error.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn delete_session(&self, id: &SessionId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        conn.prepare_cached("DELETE FROM sessions WHERE id = ?1")?.execute([id.as_str()])?;
        Ok(())
    }

    /// Marks sessions that a previous process left busy as failed.
    ///
    /// Sessions in `Starting`, `Running`, `AwaitingPermission` or `AwaitingInput` become
    /// `Failed { reason: "server restarted" }`
    /// with `updated_at_ms = now_ms`. Other sessions are not touched. Returns how many changed.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn recover_after_restart(&self, now_ms: i64) -> Result<usize, StoreError> {
        let failed = SessionState::Failed { reason: "server restarted".to_owned() };
        let json = serde_json::to_string(&failed)?;
        let kind = state_kind(&failed)?;
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached(
                "UPDATE sessions SET state = ?1, state_kind = ?2, updated_at_ms = ?3
                 WHERE state_kind IN ('starting', 'running', 'awaiting_permission', 'awaiting_input')",
            )?
            .execute(params![json, kind, now_ms])?;
        Ok(changed)
    }
}

/// Turns an update that matched no row into [`StoreError::SessionNotFound`].
fn require_found(changed: usize, id: &SessionId) -> Result<(), StoreError> {
    if changed == 0 { Err(StoreError::SessionNotFound(id.to_string())) } else { Ok(()) }
}
