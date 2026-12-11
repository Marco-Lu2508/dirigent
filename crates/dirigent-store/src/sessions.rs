//! Session rows: creation, state, titles, metadata, listing and deletion.

use dirigent_types::{
    ActivityMark, ActivityOutcome, AgentBinding, AgentCapabilities, AgentCommandInfo, AgentId, ContextUsage,
    ForkOrigin, ProjectId, QueueState, SessionDetail, SessionEventKind, SessionId, SessionInfo, SessionState,
    TitleSource,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::StoreError;
use crate::store::Store;

/// Column list shared by every session query, in the order [`RawSession::into_info`] reads them.
const SESSION_COLUMNS: &str = "id, agent_id, title, cwd, state, created_at_ms, updated_at_ms, project_id, \
    archived_at_ms, forked_from, activity_at_ms, activity_outcome, activity_unhandled, agent_session_id, profile";

/// The `state_kind` values of busy sessions, as SQL.
pub(crate) const BUSY_KINDS: &str = "'starting', 'running', 'awaiting_permission', 'awaiting_input'";

/// A session row before its JSON columns are decoded.
struct RawSession {
    id: String,
    agent_id: String,
    title: String,
    cwd: String,
    state: String,
    created_at_ms: i64,
    updated_at_ms: i64,
    project_id: Option<String>,
    archived_at_ms: Option<i64>,
    forked_from: Option<String>,
    activity_at_ms: Option<i64>,
    activity_outcome: Option<String>,
    activity_unhandled: i64,
    agent_session_id: Option<String>,
    profile: Option<String>,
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
            project_id: row.get(7)?,
            archived_at_ms: row.get(8)?,
            forked_from: row.get(9)?,
            activity_at_ms: row.get(10)?,
            activity_outcome: row.get(11)?,
            activity_unhandled: row.get(12)?,
            agent_session_id: row.get(13)?,
            profile: row.get(14)?,
        })
    }

    fn into_info(self) -> Result<SessionInfo, StoreError> {
        let activity = self
            .activity_at_ms
            .map(|at_ms| {
                Ok::<ActivityMark, StoreError>(ActivityMark {
                    at_ms,
                    outcome: parse_snake(self.activity_outcome.as_deref().unwrap_or_default())?,
                    unhandled: self.activity_unhandled != 0,
                })
            })
            .transpose()?;
        let forked_from = self.forked_from.as_deref().map(serde_json::from_str::<ForkOrigin>).transpose()?;
        Ok(SessionInfo {
            id: SessionId::new(self.id),
            agent_id: AgentId::new(self.agent_id),
            title: self.title,
            cwd: self.cwd,
            state: serde_json::from_str(&self.state)?,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            project_id: self.project_id.map(ProjectId::new),
            archived_at_ms: self.archived_at_ms,
            forked_from,
            activity,
            agent_session_id: self.agent_session_id,
            profile: self.profile,
        })
    }
}

/// The serde string form of a unit enum (`"snake_case"`), as stored in its own column.
pub(crate) fn snake<T: Serialize>(value: &T) -> Result<String, StoreError> {
    Ok(serde_json::to_value(value)?.as_str().unwrap_or_default().to_owned())
}

/// Parses the serde string form of a unit enum back into the enum.
pub(crate) fn parse_snake<T: DeserializeOwned>(text: &str) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(text.to_owned())).map_err(StoreError::from)
}

/// The serde tag of a state (`"starting"`, `"awaiting_permission"`, ...), stored in its own indexed column.
pub(crate) fn state_kind(state: &SessionState) -> Result<String, StoreError> {
    let value = serde_json::to_value(state)?;
    Ok(value.get("state").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned())
}

/// Turns an update that matched no row into [`StoreError::SessionNotFound`].
pub(crate) fn require_found(changed: usize, id: &SessionId) -> Result<(), StoreError> {
    if changed == 0 { Err(StoreError::SessionNotFound(id.to_string())) } else { Ok(()) }
}

/// Fails with [`StoreError::SessionNotFound`] unless the session row exists.
pub(crate) fn require_session(conn: &Connection, id: &SessionId) -> Result<(), StoreError> {
    let found = conn.prepare_cached("SELECT 1 FROM sessions WHERE id = ?1")?.exists([id.as_str()])?;
    if found { Ok(()) } else { Err(StoreError::SessionNotFound(id.to_string())) }
}

/// Writes one session row with every field. Shared by [`Store::insert_session`] and [`Store::create_fork`].
pub(crate) fn insert_row(conn: &Connection, info: &SessionInfo) -> Result<(), StoreError> {
    let state = serde_json::to_string(&info.state)?;
    let kind = state_kind(&info.state)?;
    let forked = info.forked_from.as_ref().map(serde_json::to_string).transpose()?;
    let (activity_at, outcome, unhandled) = match info.activity {
        Some(mark) => (Some(mark.at_ms), Some(snake(&mark.outcome)?), i64::from(mark.unhandled)),
        None => (None, None, 0),
    };
    conn.prepare_cached(
        "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms,
             project_id, archived_at_ms, forked_from, activity_at_ms, activity_outcome, activity_unhandled,
             agent_session_id, profile)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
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
        info.project_id.as_ref().map(ProjectId::as_str),
        info.archived_at_ms,
        forked,
        activity_at,
        outcome,
        unhandled,
        info.agent_session_id.as_deref(),
        info.profile.as_deref(),
    ])?;
    Ok(())
}

/// Reads a session's title source inside an open connection.
pub(crate) fn title_source_text(conn: &Connection, id: &SessionId) -> Result<String, StoreError> {
    let raw: Option<String> = conn
        .prepare_cached("SELECT title_source FROM sessions WHERE id = ?1")?
        .query_row([id.as_str()], |row| row.get(0))
        .optional()?;
    raw.ok_or_else(|| StoreError::SessionNotFound(id.to_string()))
}

/// Who started a session: the session that started it (agent-started sessions only) and its origin kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionOrigin {
    /// The parent session, `None` for sessions the user started.
    pub parent: Option<SessionId>,
    /// `user`, `agent` or `task`.
    pub origin: String,
}

impl Store {
    /// Reads who started a session (migration `0005_orch` columns `parent_session_id` and `origin`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn session_origin(&self, id: &SessionId) -> Result<SessionOrigin, StoreError> {
        let conn = self.conn()?;
        let raw: Option<(Option<String>, String)> = conn
            .prepare_cached("SELECT parent_session_id, origin FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let (parent, origin) = raw.ok_or_else(|| StoreError::SessionNotFound(id.to_string()))?;
        Ok(SessionOrigin { parent: parent.map(SessionId::new), origin })
    }

    /// Records who started a session. `origin` must be `user`, `agent`, `task` or `imported` (a read-only session
    /// written from an exported envelope).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Rejected`] for any other origin, [`StoreError::SessionNotFound`] if the session does
    /// not exist.
    pub fn set_session_origin(
        &self,
        id: &SessionId,
        parent: Option<&SessionId>,
        origin: &str,
    ) -> Result<(), StoreError> {
        if !matches!(origin, "user" | "agent" | "task" | "imported") {
            return Err(StoreError::Rejected(format!("unknown session origin `{origin}`")));
        }
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET parent_session_id = ?1, origin = ?2 WHERE id = ?3")?
            .execute(params![parent.map(SessionId::as_str), origin, id.as_str()])?;
        require_found(changed, id)
    }

    /// Inserts a new session. Its events are added later with [`Store::append_events`].
    ///
    /// # Errors
    ///
    /// Fails if the id already exists or the database cannot be written.
    pub fn insert_session(&self, info: &SessionInfo) -> Result<(), StoreError> {
        insert_row(&*self.conn()?, info)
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

    /// Renames a session as the user does: the title source becomes [`TitleSource::User`], which no later
    /// automatic title can replace.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn rename_session(&self, id: &SessionId, title: &str, updated_at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached(
                "UPDATE sessions SET title = ?1, title_source = 'user', updated_at_ms = ?2 WHERE id = ?3",
            )?
            .execute(params![title, updated_at_ms, id.as_str()])?;
        require_found(changed, id)
    }

    /// Sets a title from `source` unless the ranking refuses it. Returns `true` when the title was stored.
    ///
    /// The refusal is not an error: an automatic title never replaces a user's rename, and a lower-ranked source
    /// never replaces a higher one (see [`TitleSource::accepts`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn set_title(
        &self,
        id: &SessionId,
        title: &str,
        source: TitleSource,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn()?;
        let current = parse_snake::<TitleSource>(&title_source_text(&conn, id)?)?;
        if !current.accepts(source) {
            return Ok(false);
        }
        conn.prepare_cached(
            "UPDATE sessions SET title = ?1, title_source = ?2, updated_at_ms = ?3 WHERE id = ?4",
        )?
        .execute(params![title, snake(&source)?, now_ms, id.as_str()])?;
        Ok(true)
    }

    /// Returns how the session's current title was set.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn get_title_source(&self, id: &SessionId) -> Result<TitleSource, StoreError> {
        parse_snake(&title_source_text(&*self.conn()?, id)?)
    }

    /// Returns one session, or `None` if it does not exist.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored JSON column is invalid.
    pub fn get_session(&self, id: &SessionId) -> Result<Option<SessionInfo>, StoreError> {
        let conn = self.conn()?;
        let raw = conn
            .prepare_cached(&format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?1"))?
            .query_row([id.as_str()], RawSession::from_row)
            .optional()?;
        raw.map(RawSession::into_info).transpose()
    }

    /// Returns the active (not archived) sessions, most recently updated first.
    ///
    /// A row whose stored JSON cannot be decoded (corrupt or written by a newer build) is skipped instead of
    /// failing the whole list; use [`Store::list_sessions_tolerant`] to learn how many rows were skipped. Use
    /// [`Store::get_session`] for the strict single-row read.
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn list_sessions(&self) -> Result<Vec<SessionInfo>, StoreError> {
        self.list_sessions_by(false)
    }

    /// Returns the archived sessions (`archived = true`) or the active ones (`false`), most recently updated
    /// first. Corrupt rows are skipped and counted; see [`Store::list_sessions`].
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn list_sessions_by(&self, archived: bool) -> Result<Vec<SessionInfo>, StoreError> {
        Ok(self.list_sessions_tolerant_by(archived)?.0)
    }

    /// Like [`Store::list_sessions`], but also returns how many rows were skipped because their stored JSON could
    /// not be decoded. Callers that surface a status (counts, health views) should report this number instead of
    /// silently dropping the sessions.
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn list_sessions_tolerant(&self) -> Result<(Vec<SessionInfo>, usize), StoreError> {
        self.list_sessions_tolerant_by(false)
    }

    /// The tolerant form of [`Store::list_sessions_by`]: `(sessions, corrupt_rows_skipped)`.
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn list_sessions_tolerant_by(&self, archived: bool) -> Result<(Vec<SessionInfo>, usize), StoreError> {
        let filter = if archived { "archived_at_ms IS NOT NULL" } else { "archived_at_ms IS NULL" };
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions WHERE {filter} ORDER BY updated_at_ms DESC, id ASC"
        ))?;
        let rows = stmt.query_map([], RawSession::from_row)?;
        let mut sessions = Vec::new();
        let mut corrupt = 0usize;
        for row in rows {
            match row {
                Ok(raw) => match raw.into_info() {
                    Ok(info) => sessions.push(info),
                    Err(_) => corrupt += 1,
                },
                Err(_) => corrupt += 1,
            }
        }
        Ok((sessions, corrupt))
    }

    /// Deletes a session and, through the foreign keys, its events, queue and attachment links. Deleting a
    /// missing session is not an error. Use [`Store::delete_session_full`] to also learn which files are now unused.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn delete_session(&self, id: &SessionId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        conn.prepare_cached("DELETE FROM sessions WHERE id = ?1")?.execute([id.as_str()])?;
        Ok(())
    }

    /// Marks sessions that a previous process left busy as failed, and pauses their queues.
    ///
    /// Sessions in `Starting`, `Running`, `AwaitingPermission` or `AwaitingInput` become
    /// `Failed { reason: "server restarted" }` with `updated_at_ms = now_ms`, get an unhandled
    /// [`ActivityOutcome::Failed`] activity mark, and have `queue_paused` set. Other sessions are not touched.
    /// Returns how many sessions changed.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn recover_after_restart(&self, now_ms: i64, reattachable: &[AgentId]) -> Result<usize, StoreError> {
        let failed = SessionState::Failed { reason: "server restarted".to_owned() };
        let json = serde_json::to_string(&failed)?;
        let kind = state_kind(&failed)?;
        let outcome = snake(&ActivityOutcome::Failed)?;
        // Sessions of agents that can re-attach keep their state; the start-up re-attach decides their fate.
        let keep = match reattachable.len() {
            0 => String::new(),
            n => format!(
                " AND agent_id NOT IN ({})",
                std::iter::repeat_n("?", n).collect::<Vec<_>>().join(", ")
            ),
        };
        let mut values: Vec<String> = vec![json, kind, now_ms.to_string(), outcome];
        values.extend(reattachable.iter().map(|id| id.as_str().to_owned()));
        let conn = self.conn()?;
        let changed = conn
            .prepare(&format!(
                "UPDATE sessions SET state = ?1, state_kind = ?2, updated_at_ms = ?3, queue_paused = 1,
                     activity_at_ms = ?3, activity_outcome = ?4, activity_unhandled = 1
                 WHERE state_kind IN ({BUSY_KINDS}){keep}"
            ))?
            .execute(rusqlite::params_from_iter(values))?;
        Ok(changed)
    }
}

/// Fields of a session's stored [`SessionDetail`] to replace. `None` keeps the stored value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailPatch {
    /// New capabilities, as last reported by the agent.
    pub capabilities: Option<AgentCapabilities>,
    /// New slash commands.
    pub commands: Option<Vec<AgentCommandInfo>>,
    /// New context usage.
    pub usage: Option<ContextUsage>,
}

impl Store {
    /// Stores the agent's own session id, the indexed copy of [`AgentBinding::agent_session_id`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn set_agent_session_id(&self, id: &SessionId, agent_session_id: &str) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET agent_session_id = ?1 WHERE id = ?2")?
            .execute(params![agent_session_id, id.as_str()])?;
        require_found(changed, id)
    }

    /// Returns the agent's own session id, if one was stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn get_agent_session_id(&self, id: &SessionId) -> Result<Option<String>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, id)?;
        let value = conn
            .prepare_cached("SELECT agent_session_id FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get::<_, Option<String>>(0))?;
        Ok(value)
    }

    /// Stores the full binding as JSON and its `agent_session_id` as the indexed copy. `None` clears both.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn set_agent_binding(
        &self,
        id: &SessionId,
        binding: Option<&AgentBinding>,
    ) -> Result<(), StoreError> {
        let json = binding.map(serde_json::to_string).transpose()?;
        let indexed = binding.map(|b| b.agent_session_id.as_str());
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET agent_binding = ?1, agent_session_id = ?2 WHERE id = ?3")?
            .execute(params![json, indexed, id.as_str()])?;
        require_found(changed, id)
    }

    /// Returns the stored [`AgentBinding`], or `None` if the session has none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist, or [`StoreError::Json`] if the
    /// stored binding is corrupt.
    pub fn agent_binding(&self, id: &SessionId) -> Result<Option<AgentBinding>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, id)?;
        let raw: Option<String> = conn
            .prepare_cached("SELECT agent_binding FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get(0))?;
        raw.map(|text| serde_json::from_str(&text).map_err(StoreError::from)).transpose()
    }

    /// Returns the agent profile the session runs under. Set once at creation; `None` is the default profile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn profile(&self, id: &SessionId) -> Result<Option<String>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, id)?;
        let value = conn
            .prepare_cached("SELECT profile FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get::<_, Option<String>>(0))?;
        Ok(value)
    }

    /// Stores the sandbox choice a session was created with: `Some(true)` runs it in the workspace's container,
    /// `Some(false)` on the host, `None` follows `sandbox.mode` at every start. Resume and fork hand this stored
    /// choice back to the directory so a sandboxed session is never silently restarted on the host.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn set_session_sandbox(&self, id: &SessionId, sandbox: Option<bool>) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET sandbox = ?1 WHERE id = ?2")?
            .execute(params![sandbox.map(i64::from), id.as_str()])?;
        require_found(changed, id)
    }

    /// Returns the stored sandbox choice: the outer `None` means no such session, the inner `None` means the
    /// session follows `sandbox.mode` at start.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn session_sandbox(&self, id: &SessionId) -> Result<Option<Option<bool>>, StoreError> {
        let conn = self.conn()?;
        let value: Option<Option<i64>> = conn
            .prepare_cached("SELECT sandbox FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get::<_, Option<i64>>(0))
            .optional()?;
        Ok(value.map(|column| column.map(|flag| flag != 0)))
    }

    /// Archives (`Some(time)`) or restores (`None`) a session. `updated_at_ms` is left unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn set_archived(&self, id: &SessionId, archived_at_ms: Option<i64>) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET archived_at_ms = ?1 WHERE id = ?2")?
            .execute(params![archived_at_ms, id.as_str()])?;
        require_found(changed, id)
    }

    /// Moves a session to a project, or out of all projects with `None`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn set_project(&self, id: &SessionId, project: Option<&ProjectId>) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET project_id = ?1 WHERE id = ?2")?
            .execute(params![project.map(ProjectId::as_str), id.as_str()])?;
        require_found(changed, id)
    }

    /// Patches the stored [`SessionDetail`]: fields set in `patch` replace the stored ones, the rest are kept.
    /// The queue is not stored here; it comes from `queue_items`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist, or [`StoreError::Json`] if the stored
    /// detail is corrupt (the row is then left unchanged).
    pub fn put_detail(&self, id: &SessionId, patch: &DetailPatch) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        require_session(&tx, id)?;
        let stored: Option<String> = tx
            .prepare_cached("SELECT detail FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get(0))?;
        let mut detail: SessionDetail = match stored {
            Some(text) => serde_json::from_str(&text)?,
            None => SessionDetail::default(),
        };
        if let Some(capabilities) = patch.capabilities {
            detail.capabilities = capabilities;
        }
        if let Some(commands) = &patch.commands {
            detail.commands.clone_from(commands);
        }
        if let Some(usage) = &patch.usage {
            detail.usage = Some(usage.clone());
        }
        detail.queue = QueueState::default();
        let json = serde_json::to_string(&detail)?;
        tx.prepare_cached("UPDATE sessions SET detail = ?1 WHERE id = ?2")?
            .execute(params![json, id.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// Folds extras events (controls, goal, autonomy, refinement, heartbeat, sub-agents) into the stored
    /// [`SessionDetail`] with [`SessionDetail::apply`]. These events are not in the event log, so a reload reads them
    /// from here.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist, or [`StoreError::Json`] if the stored
    /// detail is corrupt.
    pub fn apply_detail_events(&self, id: &SessionId, events: &[SessionEventKind]) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        require_session(&tx, id)?;
        let stored: Option<String> = tx
            .prepare_cached("SELECT detail FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get(0))?;
        let mut detail: SessionDetail = match stored {
            Some(text) => serde_json::from_str(&text)?,
            None => SessionDetail::default(),
        };
        for event in events {
            detail.apply(event);
        }
        detail.queue = QueueState::default();
        let json = serde_json::to_string(&detail)?;
        tx.prepare_cached("UPDATE sessions SET detail = ?1 WHERE id = ?2")?
            .execute(params![json, id.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// Returns the session's detail: the stored metadata with its queue filled in from `queue_items`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist, or [`StoreError::Json`] if the stored
    /// detail is corrupt.
    pub fn get_detail(&self, id: &SessionId) -> Result<SessionDetail, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        require_session(&tx, id)?;
        let stored: Option<String> = tx
            .prepare_cached("SELECT detail FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get(0))?;
        let mut detail: SessionDetail = match stored {
            Some(text) => serde_json::from_str(&text)?,
            None => SessionDetail::default(),
        };
        detail.queue = crate::queue::load_in(&tx, id)?;
        tx.commit()?;
        Ok(detail)
    }
}
