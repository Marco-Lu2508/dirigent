//! The per-session prompt queue (CV-09): messages waiting to be sent, in order, and the paused flag.
//! Items live in `queue_items`; the paused flag lives on the session row.

use dirigent_types::{AttachmentId, AttachmentMeta, QueueItemId, QueueState, QueuedMessage, SessionId};
use rusqlite::{Connection, params};

use crate::attachments;
use crate::error::StoreError;
use crate::sessions::require_session;
use crate::store::Store;

/// Most messages one session's queue may hold.
pub const QUEUE_CAP: usize = 50;

/// Returns the queue of a session: items in position order, then the paused flag.
pub(crate) fn load_in(conn: &Connection, session: &SessionId) -> Result<QueueState, StoreError> {
    require_session(conn, session)?;
    let paused: i64 = conn
        .prepare_cached("SELECT queue_paused FROM sessions WHERE id = ?1")?
        .query_row([session.as_str()], |row| row.get(0))?;
    let rows = conn
        .prepare_cached(
            "SELECT id, text, attachment_ids, created_at_ms FROM queue_items
             WHERE session_id = ?1 ORDER BY position ASC, id ASC",
        )?
        .query_map([session.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, rusqlite::Error>>()?;
    let mut items = Vec::with_capacity(rows.len());
    for (id, text, attachment_ids, created_at_ms) in rows {
        let ids: Vec<String> = serde_json::from_str(&attachment_ids)?;
        let mut attachments_meta: Vec<AttachmentMeta> = Vec::with_capacity(ids.len());
        for raw in ids {
            if let Some(record) = attachments::get_in(conn, &AttachmentId::new(raw))? {
                attachments_meta.push(record.meta);
            }
        }
        items.push(QueuedMessage {
            id: QueueItemId::new(id),
            text,
            attachments: attachments_meta,
            created_at_ms,
        });
    }
    Ok(QueueState { items, paused: paused != 0 })
}

/// The attachment ids of a queued message, as stored in `attachment_ids`.
fn attachment_json(item: &QueuedMessage) -> Result<String, StoreError> {
    let ids: Vec<&str> = item.attachments.iter().map(|meta| meta.id.as_str()).collect();
    Ok(serde_json::to_string(&ids)?)
}

/// Fails with [`StoreError::NotFound`] unless the queue of `session` holds `item`.
fn require_item(conn: &Connection, session: &SessionId, item: &QueueItemId) -> Result<(), StoreError> {
    let found = conn
        .prepare_cached("SELECT 1 FROM queue_items WHERE id = ?1 AND session_id = ?2")?
        .exists(params![item.as_str(), session.as_str()])?;
    if found { Ok(()) } else { Err(StoreError::NotFound(format!("queue item {item}"))) }
}

impl Store {
    /// Returns a session's queue. A session with no queued messages yields an empty list.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session, or a database or JSON error.
    pub fn queue_load(&self, session: &SessionId) -> Result<QueueState, StoreError> {
        load_in(&*self.conn()?, session)
    }

    /// Appends a message to the end of a session's queue.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] when the queue already holds [`QUEUE_CAP`] messages, and
    /// [`StoreError::SessionNotFound`] for an unknown session. A message whose attachments are not linked to the
    /// session is still accepted; the attachment links are made by the server before it queues.
    pub fn queue_push(&self, session: &SessionId, item: &QueuedMessage) -> Result<(), StoreError> {
        let conn = self.conn()?;
        require_session(&conn, session)?;
        let count: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM queue_items WHERE session_id = ?1")?
            .query_row([session.as_str()], |row| row.get(0))?;
        if usize::try_from(count).unwrap_or(usize::MAX) >= QUEUE_CAP {
            return Err(StoreError::Conflict(format!("queue is full ({QUEUE_CAP} messages)")));
        }
        conn.prepare_cached(
            "INSERT INTO queue_items (id, session_id, position, text, attachment_ids, created_at_ms)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(position), -1) + 1 FROM queue_items WHERE session_id = ?2),
                     ?3, ?4, ?5)",
        )?
        .execute(params![
            item.id.as_str(),
            session.as_str(),
            item.text,
            attachment_json(item)?,
            item.created_at_ms,
        ])?;
        Ok(())
    }

    /// Replaces the text and attachments of a queued message, keeping its place.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the session has no such item.
    pub fn queue_update(&self, session: &SessionId, item: &QueuedMessage) -> Result<(), StoreError> {
        let conn = self.conn()?;
        require_item(&conn, session, &item.id)?;
        conn.prepare_cached("UPDATE queue_items SET text = ?1, attachment_ids = ?2 WHERE id = ?3")?
            .execute(params![item.text, attachment_json(item)?, item.id.as_str()])?;
        Ok(())
    }

    /// Removes one queued message. The remaining positions keep their relative order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the session has no such item.
    pub fn queue_remove(&self, session: &SessionId, item: &QueueItemId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        require_item(&conn, session, item)?;
        conn.prepare_cached("DELETE FROM queue_items WHERE id = ?1")?.execute([item.as_str()])?;
        Ok(())
    }

    /// Puts the queue in the given order. `order` must list every queued item exactly once.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if `order` is not a permutation of the queue's items, and
    /// [`StoreError::NotFound`] for an unknown session.
    pub fn queue_reorder(&self, session: &SessionId, order: &[QueueItemId]) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        require_session(&conn, session)?;
        let tx = conn.transaction()?;
        let stored: Vec<String> = tx
            .prepare_cached("SELECT id FROM queue_items WHERE session_id = ?1")?
            .query_map([session.as_str()], |row| row.get(0))?
            .collect::<Result<_, rusqlite::Error>>()?;
        let mut expected = stored.clone();
        expected.sort();
        let mut given: Vec<&str> = order.iter().map(QueueItemId::as_str).collect();
        given.sort_unstable();
        if given.len() != expected.len() || given.iter().zip(&expected).any(|(a, b)| *a != b.as_str()) {
            return Err(StoreError::Conflict("reorder must list every queued item exactly once".to_owned()));
        }
        for (position, item) in order.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            tx.prepare_cached("UPDATE queue_items SET position = ?1 WHERE id = ?2")?
                .execute(params![position, item.as_str()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes every queued message of a session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session.
    pub fn queue_clear(&self, session: &SessionId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        require_session(&conn, session)?;
        conn.prepare_cached("DELETE FROM queue_items WHERE session_id = ?1")?.execute([session.as_str()])?;
        Ok(())
    }

    /// Sets the paused flag of a session's queue.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session.
    pub fn queue_set_paused(&self, session: &SessionId, paused: bool) -> Result<(), StoreError> {
        let conn = self.conn()?;
        require_session(&conn, session)?;
        conn.prepare_cached("UPDATE sessions SET queue_paused = ?1 WHERE id = ?2")?
            .execute(params![i64::from(paused), session.as_str()])?;
        Ok(())
    }
}
