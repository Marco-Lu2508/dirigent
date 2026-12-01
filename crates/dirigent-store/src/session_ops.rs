//! Session lifecycle operations (CV-09): activity marks, idle detaching, forks and full deletion.

use dirigent_types::{
    ActivityOutcome, AgentId, AttachmentId, SessionEventKind, SessionId, SessionInfo, SessionState,
};
use rusqlite::{OptionalExtension, params};

use crate::attachments;
use crate::error::StoreError;
use crate::sessions::{BUSY_KINDS, insert_row, require_found, require_session, snake};
use crate::store::Store;

impl Store {
    /// Records the last finished piece of work and marks it unhandled.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn mark_activity(
        &self,
        id: &SessionId,
        outcome: ActivityOutcome,
        at_ms: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached(
                "UPDATE sessions SET activity_at_ms = ?1, activity_outcome = ?2, activity_unhandled = 1 WHERE id = ?3",
            )?
            .execute(params![at_ms, snake(&outcome)?, id.as_str()])?;
        require_found(changed, id)
    }

    /// Marks activity as handled for the given sessions; an empty slice means every session. Busy sessions are
    /// skipped. Returns the sessions whose mark actually changed; clearing twice changes nothing the second time.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or written.
    pub fn clear_activity(&self, ids: &[SessionId]) -> Result<Vec<SessionId>, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let candidates: Vec<String> = if ids.is_empty() {
            tx.prepare_cached(&format!(
                "SELECT id FROM sessions WHERE activity_unhandled = 1 AND state_kind NOT IN ({BUSY_KINDS})"
            ))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, rusqlite::Error>>()?
        } else {
            let mut found = Vec::new();
            for id in ids {
                let hit: Option<String> = tx
                    .prepare_cached(&format!(
                        "SELECT id FROM sessions WHERE id = ?1 AND activity_unhandled = 1
                         AND state_kind NOT IN ({BUSY_KINDS})"
                    ))?
                    .query_row([id.as_str()], |row| row.get(0))
                    .optional()?;
                found.extend(hit);
            }
            found
        };
        for id in &candidates {
            tx.prepare_cached("UPDATE sessions SET activity_unhandled = 0 WHERE id = ?1")?.execute([id])?;
        }
        tx.commit()?;
        Ok(candidates.into_iter().map(SessionId::new).collect())
    }

    /// Closes every idle session (`Idle` becomes `Closed`) except those of reattachable agents, and returns how many
    /// changed. Idle sessions of reattachable agents stay Idle so the start-up re-attach can resume them.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn detach_idle_sessions(&self, now_ms: i64, reattachable: &[AgentId]) -> Result<usize, StoreError> {
        let json = serde_json::to_string(&SessionState::Closed)?;
        let keep = match reattachable.len() {
            0 => String::new(),
            n => format!(
                " AND agent_id NOT IN ({})",
                std::iter::repeat_n("?", n).collect::<Vec<_>>().join(", ")
            ),
        };
        let mut values: Vec<String> = vec![json, now_ms.to_string()];
        values.extend(reattachable.iter().map(|id| id.as_str().to_owned()));
        let conn = self.conn()?;
        let changed = conn
            .prepare(&format!(
                "UPDATE sessions SET state = ?1, state_kind = 'closed', updated_at_ms = ?2 WHERE state_kind = 'idle'{keep}"
            ))?
            .execute(rusqlite::params_from_iter(values))?;
        Ok(changed)
    }

    /// Returns the replay context a fork still owes its first prompt, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn pending_context(&self, id: &SessionId) -> Result<Option<String>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, id)?;
        let value = conn
            .prepare_cached("SELECT pending_context FROM sessions WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get::<_, Option<String>>(0))?;
        Ok(value)
    }

    /// Clears the pending fork context, after the first accepted prompt.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] if the session does not exist.
    pub fn clear_pending_context(&self, id: &SessionId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE sessions SET pending_context = NULL WHERE id = ?1")?
            .execute([id.as_str()])?;
        require_found(changed, id)
    }

    /// Creates a fork in one transaction: the session row, its events in order (only those the log keeps),
    /// the pending replay `context`, and the links to `attachment_ids`. If anything fails, nothing is stored.
    ///
    /// # Errors
    ///
    /// Fails if the id already exists (no rows or events are written), an attachment is unknown, or the database
    /// cannot be written.
    pub fn create_fork(
        &self,
        info: &SessionInfo,
        events: &[SessionEventKind],
        context: Option<&str>,
        attachment_ids: &[AttachmentId],
    ) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        insert_row(&tx, info)?;
        if let Some(text) = context {
            tx.prepare_cached("UPDATE sessions SET pending_context = ?1 WHERE id = ?2")?
                .execute(params![text, info.id.as_str()])?;
        }
        let logged: Vec<&SessionEventKind> = events.iter().filter(|event| event.persists_in_log()).collect();
        for (seq, event) in logged.into_iter().enumerate() {
            let payload = serde_json::to_string(event)?;
            let seq = i64::try_from(seq).unwrap_or(i64::MAX);
            tx.prepare_cached("INSERT INTO events (session_id, seq, payload) VALUES (?1, ?2, ?3)")?
                .execute(params![info.id.as_str(), seq, payload])?;
        }
        attachments::link_in(&tx, attachment_ids, &info.id)?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes a session with its events, queue and attachment links, and removes attachment rows that only it
    /// used. Returns the SHA-256 hashes that no attachment row names any more, so the caller can delete the files.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session.
    pub fn delete_session_full(&self, id: &SessionId) -> Result<Vec<String>, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        require_session(&tx, id)?;
        let linked: Vec<String> = tx
            .prepare_cached("SELECT attachment_id FROM attachment_refs WHERE session_id = ?1")?
            .query_map([id.as_str()], |row| row.get(0))?
            .collect::<Result<_, rusqlite::Error>>()?;
        tx.prepare_cached("DELETE FROM sessions WHERE id = ?1")?.execute([id.as_str()])?;
        let mut freed = Vec::new();
        for attachment in linked {
            let still_linked = tx
                .prepare_cached("SELECT EXISTS (SELECT 1 FROM attachment_refs WHERE attachment_id = ?1)")?
                .query_row([&attachment], |row| row.get::<_, bool>(0))?;
            if still_linked {
                continue;
            }
            let sha: Option<String> = tx
                .prepare_cached("SELECT sha256 FROM attachments WHERE id = ?1")?
                .query_row([&attachment], |row| row.get(0))
                .optional()?;
            tx.prepare_cached("DELETE FROM attachments WHERE id = ?1")?.execute([&attachment])?;
            if let Some(sha) = sha {
                freed.push(sha);
            }
        }
        let mut unused = Vec::new();
        for sha in freed {
            if !attachments::sha_in_use_in(&tx, &sha)? && !unused.contains(&sha) {
                unused.push(sha);
            }
        }
        tx.commit()?;
        Ok(unused)
    }
}
