//! Session mentions (CX4, decision D4): a stored `@session` link from one message of a session to another session.
//! Rows live in `session_mentions` (migration 0004). Both ends must exist when the link is added; deleting either
//! session removes its links by cascade. The mentioned session may be archived.

use dirigent_types::{Mention, SessionId};
use rusqlite::params;

use crate::error::StoreError;
use crate::orch::now_ms;
use crate::sessions::require_session;
use crate::store::Store;

/// Turns a stored sequence number back into `u64`. Rows are written only from `u64` values, so a failure here means
/// the database was changed by hand; it is reported instead of hidden.
fn stored_seq(raw: i64) -> Result<u64, StoreError> {
    u64::try_from(raw).map_err(|_| StoreError::Rejected(format!("stored message sequence is invalid: {raw}")))
}

impl Store {
    /// Records that message `seq` of session `from` mentions session `to`, and returns the stored link.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Rejected`] when `from == to` or `seq` does not fit in a signed 64-bit integer,
    /// [`StoreError::SessionNotFound`] when either session does not exist, or a database error.
    pub fn add_mention(&self, from: &SessionId, to: &SessionId, seq: u64) -> Result<Mention, StoreError> {
        if from == to {
            return Err(StoreError::Rejected("a session cannot mention itself".to_owned()));
        }
        let seq_db = i64::try_from(seq)
            .map_err(|_| StoreError::Rejected(format!("message sequence {seq} is too large")))?;
        let created_at_ms = now_ms();
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        require_session(&tx, from)?;
        require_session(&tx, to)?;
        tx.prepare_cached(
            "INSERT INTO session_mentions (from_session, to_session, message_seq, created_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute(params![from.as_str(), to.as_str(), seq_db, created_at_ms])?;
        tx.commit()?;
        Ok(Mention { from: from.clone(), to: to.clone(), message_seq: seq, created_at_ms })
    }

    /// Lists the mentions that point at session `to`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session, or a database error.
    pub fn mentions_into(&self, to: &SessionId) -> Result<Vec<Mention>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, to)?;
        let rows: Vec<(String, i64, i64)> = conn
            .prepare_cached(
                "SELECT from_session, message_seq, created_at_ms FROM session_mentions
                 WHERE to_session = ?1 ORDER BY created_at_ms ASC, id ASC",
            )?
            .query_map([to.as_str()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(|(from, seq, created_at_ms)| {
                Ok(Mention {
                    from: SessionId::new(from),
                    to: to.clone(),
                    message_seq: stored_seq(seq)?,
                    created_at_ms,
                })
            })
            .collect()
    }
}
