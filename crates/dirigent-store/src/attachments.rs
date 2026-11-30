//! Attachments (CV-09): the rows behind uploaded files, their links to sessions, and garbage collection.
//! The bytes live in the server's content store, named by the row's SHA-256; this module keeps only metadata.

use std::collections::BTreeSet;

use dirigent_types::{AttachmentId, AttachmentKind, AttachmentMeta, SessionId};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreError;
use crate::sessions::{parse_snake, require_session, snake};
use crate::store::Store;

/// An attachment row: its metadata, the content hash that names its file, and when it was stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRecord {
    /// The metadata transcripts and queues refer to.
    pub meta: AttachmentMeta,
    /// SHA-256 of the bytes, lowercase hex. Several attachments may share one file.
    pub sha256: String,
    /// When the attachment was stored, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
}

/// Reads one attachment row on an open connection.
pub(crate) fn get_in(conn: &Connection, id: &AttachmentId) -> Result<Option<AttachmentRecord>, StoreError> {
    let raw = conn
        .prepare_cached(
            "SELECT id, sha256, name, mime, kind, size, created_at_ms FROM attachments WHERE id = ?1",
        )?
        .query_row([id.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })
        .optional()?;
    raw.map(|(id, sha256, name, mime, kind, size, created_at_ms)| {
        Ok::<AttachmentRecord, StoreError>(AttachmentRecord {
            meta: AttachmentMeta {
                id: AttachmentId::new(id),
                name,
                mime,
                kind: parse_snake::<AttachmentKind>(&kind)?,
                size: u64::try_from(size).unwrap_or_default(),
            },
            sha256,
            created_at_ms,
        })
    })
    .transpose()
}

/// Links attachments to a session on an open connection. Idempotent; unknown attachments or sessions fail.
pub(crate) fn link_in(
    conn: &Connection,
    ids: &[AttachmentId],
    session: &SessionId,
) -> Result<(), StoreError> {
    require_session(conn, session)?;
    for id in ids {
        if get_in(conn, id)?.is_none() {
            return Err(StoreError::NotFound(format!("attachment {id}")));
        }
        conn.prepare_cached(
            "INSERT OR IGNORE INTO attachment_refs (attachment_id, session_id) VALUES (?1, ?2)",
        )?
        .execute(params![id.as_str(), session.as_str()])?;
    }
    Ok(())
}

/// True if some attachment row still names this hash, on an open connection.
pub(crate) fn sha_in_use_in(conn: &Connection, sha256: &str) -> Result<bool, StoreError> {
    let used = conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM attachments WHERE sha256 = ?1)")?
        .query_row([sha256], |row| row.get::<_, bool>(0))?;
    Ok(used)
}

impl Store {
    /// Stores an attachment row. The bytes are the server's job; this only records their metadata.
    ///
    /// # Errors
    ///
    /// Fails if the id already exists or the database cannot be written.
    pub fn attachment_insert(&self, record: &AttachmentRecord) -> Result<(), StoreError> {
        let kind = snake(&record.meta.kind)?;
        let size = i64::try_from(record.meta.size).unwrap_or(i64::MAX);
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO attachments (id, sha256, name, mime, kind, size, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?
        .execute(params![
            record.meta.id.as_str(),
            record.sha256,
            record.meta.name,
            record.meta.mime,
            kind,
            size,
            record.created_at_ms,
        ])?;
        Ok(())
    }

    /// Returns one attachment row, or `None` if it does not exist.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored kind is unknown.
    pub fn attachment_get(&self, id: &AttachmentId) -> Result<Option<AttachmentRecord>, StoreError> {
        get_in(&*self.conn()?, id)
    }

    /// Links attachments to a session. Linking the same pair again changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] or [`StoreError::NotFound`] for an unknown session or attachment;
    /// in that case no link is written.
    pub fn attachment_link(&self, ids: &[AttachmentId], session: &SessionId) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        link_in(&tx, ids, session)?;
        tx.commit()?;
        Ok(())
    }

    /// Removes attachment rows older than `cutoff_ms` that no session links to. Returns the hashes that no
    /// attachment row names any more, each once, so the caller can delete those files.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or written.
    pub fn attachment_gc(&self, cutoff_ms: i64) -> Result<Vec<String>, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let stale: Vec<(String, String)> = tx
            .prepare(
                "SELECT id, sha256 FROM attachments WHERE created_at_ms < ?1
                 AND id NOT IN (SELECT attachment_id FROM attachment_refs)",
            )?
            .query_map([cutoff_ms], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;
        for (id, _) in &stale {
            tx.prepare_cached("DELETE FROM attachments WHERE id = ?1")?.execute([id])?;
        }
        let mut orphans = BTreeSet::new();
        for (_, sha256) in &stale {
            if !sha_in_use_in(&tx, sha256)? {
                orphans.insert(sha256.clone());
            }
        }
        tx.commit()?;
        Ok(orphans.into_iter().collect())
    }

    /// True if any attachment row names this SHA-256.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn attachment_sha_in_use(&self, sha256: &str) -> Result<bool, StoreError> {
        sha_in_use_in(&*self.conn()?, sha256)
    }
}
