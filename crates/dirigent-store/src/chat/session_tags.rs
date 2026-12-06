//! Session tags (CX3): a validated tag set per session, tag counts, and lookup of sessions by tag.
//! Rows live in `session_tags` (migration 0004). Deleting a session removes its tags by cascade.

use std::collections::BTreeSet;

use dirigent_types::{SessionId, Tag, TagCounts};
use rusqlite::params;

use crate::error::StoreError;
use crate::sessions::require_session;
use crate::store::Store;

/// Most distinct tags one session may carry.
pub const MAX_TAGS_PER_SESSION: usize = 16;

/// Largest `limit` accepted by [`Store::sessions_with_tag`].
pub const MAX_LOOKUP_LIMIT: usize = 200;

/// Turns a stored tag string back into a [`Tag`]. Rows are written only from validated tags, so a failure here
/// means the database was changed by hand; it is reported instead of hidden.
fn parse_stored_tag(raw: String) -> Result<Tag, StoreError> {
    Tag::new(raw).map_err(|err| StoreError::Rejected(format!("stored tag is invalid: {err}")))
}

impl Store {
    /// Replaces the tags of a session with `tags`, in one transaction. Duplicate tags count once.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] when more than [`MAX_TAGS_PER_SESSION`] distinct tags are given (the
    /// previous set is kept), [`StoreError::SessionNotFound`] for an unknown session, or a database error.
    pub fn set_tags(&self, session: &SessionId, tags: &[Tag]) -> Result<(), StoreError> {
        let unique: BTreeSet<&str> = tags.iter().map(Tag::as_str).collect();
        let mut conn = self.conn()?;
        require_session(&conn, session)?;
        // The cap is checked after the delete, inside the transaction: an early return drops `tx` and rolls the
        // delete back, so the previous set survives.
        let tx = conn.transaction()?;
        tx.prepare_cached("DELETE FROM session_tags WHERE session_id = ?1")?.execute([session.as_str()])?;
        if unique.len() > MAX_TAGS_PER_SESSION {
            return Err(StoreError::Conflict(format!(
                "a session holds at most {MAX_TAGS_PER_SESSION} tags, got {}",
                unique.len()
            )));
        }
        for tag in &unique {
            tx.prepare_cached("INSERT INTO session_tags (session_id, tag) VALUES (?1, ?2)")?
                .execute(params![session.as_str(), tag])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns the tags of a session, in tag order. A session without tags yields an empty list.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session, or a database error.
    pub fn tags_of(&self, session: &SessionId) -> Result<Vec<Tag>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, session)?;
        let raw: Vec<String> = conn
            .prepare_cached("SELECT tag FROM session_tags WHERE session_id = ?1 ORDER BY tag ASC")?
            .query_map([session.as_str()], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        raw.into_iter().map(parse_stored_tag).collect()
    }

    /// Counts the sessions that carry each tag, in tag order. Tags on no session do not appear.
    ///
    /// # Errors
    ///
    /// Returns a database error if the table cannot be read.
    pub fn counts(&self) -> Result<TagCounts, StoreError> {
        let conn = self.conn()?;
        let rows: Vec<(String, i64)> = conn
            .prepare_cached("SELECT tag, COUNT(*) FROM session_tags GROUP BY tag ORDER BY tag ASC")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let counts = rows
            .into_iter()
            .map(|(raw, n)| Ok((parse_stored_tag(raw)?, u32::try_from(n).unwrap_or(u32::MAX))))
            .collect::<Result<Vec<_>, StoreError>>()?;
        Ok(TagCounts { counts })
    }

    /// Lists the ids of sessions carrying `tag`, most recently updated first. `archived` selects archived
    /// sessions (`true`) or active ones (`false`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Rejected`] when `limit` is above [`MAX_LOOKUP_LIMIT`], or a database error.
    pub fn sessions_with_tag(
        &self,
        tag: &Tag,
        archived: bool,
        limit: usize,
    ) -> Result<Vec<SessionId>, StoreError> {
        if limit > MAX_LOOKUP_LIMIT {
            return Err(StoreError::Rejected(format!(
                "limit {limit} is above the maximum of {MAX_LOOKUP_LIMIT}"
            )));
        }
        // The filter is one of two fixed fragments; the tag and the limit are bound parameters.
        let filter = if archived { "s.archived_at_ms IS NOT NULL" } else { "s.archived_at_ms IS NULL" };
        let sql = format!(
            "SELECT t.session_id FROM session_tags t JOIN sessions s ON s.id = t.session_id
             WHERE t.tag = ?1 AND {filter}
             ORDER BY s.updated_at_ms DESC, t.session_id ASC LIMIT ?2"
        );
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let conn = self.conn()?;
        let ids: Vec<String> = conn
            .prepare_cached(&sql)?
            .query_map(params![tag.as_str(), limit], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids.into_iter().map(SessionId::new).collect())
    }
}
