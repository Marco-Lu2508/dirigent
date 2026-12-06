//! Share links (CX4, decision D5): read-only snapshot links to a session.
//! Rows live in `share_links` (migration 0004). The caller generates the token and passes its SHA-256 digest; the store
//! never sees or keeps the plain token. `resolve` honours expiry and revocation, both checked in the same query.

use dirigent_types::{SessionId, ShareId, ShareSummary};
use rusqlite::{OptionalExtension, params};

use crate::error::StoreError;
use crate::orch::now_ms;
use crate::sessions::require_session;
use crate::store::Store;

/// Length of the stored token digest (SHA-256).
pub const TOKEN_HASH_LEN: usize = 32;

impl Store {
    /// Creates a share link for `session` that expires at `expires_at_ms` (Unix milliseconds). Only `token_hash`
    /// is stored. Returns the link without its hash.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session, or a database error (including a duplicate
    /// token hash).
    pub fn create_share(
        &self,
        session: &SessionId,
        expires_at_ms: i64,
        token_hash: &[u8; TOKEN_HASH_LEN],
    ) -> Result<ShareSummary, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, session)?;
        let id = ShareId::new(uuid::Uuid::now_v7().to_string());
        let created_at_ms = now_ms();
        conn.prepare_cached(
            "INSERT INTO share_links (id, session_id, token_hash, created_at_ms, expires_at_ms, revoked_at_ms, views)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0)",
        )?
        .execute(params![id.as_str(), session.as_str(), token_hash.as_slice(), created_at_ms, expires_at_ms])?;
        Ok(ShareSummary { id, created_at_ms, expires_at_ms, revoked_at_ms: None, views: 0 })
    }

    /// Returns the session a token digest opens, or `None` when no link matches, the link is revoked, or
    /// `expires_at_ms <= now_ms`.
    ///
    /// # Errors
    ///
    /// Returns a database error if the table cannot be read.
    pub fn resolve(
        &self,
        token_hash: &[u8; TOKEN_HASH_LEN],
        now_ms: i64,
    ) -> Result<Option<SessionId>, StoreError> {
        let conn = self.conn()?;
        let session: Option<String> = conn
            .prepare_cached(
                "SELECT session_id FROM share_links
                 WHERE token_hash = ?1 AND revoked_at_ms IS NULL AND expires_at_ms > ?2",
            )?
            .query_row(params![token_hash.as_slice(), now_ms], |row| row.get(0))
            .optional()?;
        Ok(session.map(SessionId::new))
    }

    /// Revokes a share link at `now_ms`. Revoking a link that is already revoked keeps the first revocation time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when no link has `id`, or a database error.
    pub fn revoke(&self, id: &ShareId, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached(
                "UPDATE share_links SET revoked_at_ms = ?2 WHERE id = ?1 AND revoked_at_ms IS NULL",
            )?
            .execute(params![id.as_str(), now_ms])?;
        if changed == 1 {
            return Ok(());
        }
        let exists = conn.prepare_cached("SELECT 1 FROM share_links WHERE id = ?1")?.exists([id.as_str()])?;
        if exists { Ok(()) } else { Err(StoreError::NotFound(format!("share link {id}"))) }
    }

    /// Counts one opening of the shared view of link `id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when no link has `id`, or a database error.
    pub fn bump_views(&self, id: &ShareId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn
            .prepare_cached("UPDATE share_links SET views = views + 1 WHERE id = ?1")?
            .execute([id.as_str()])?;
        if changed == 1 { Ok(()) } else { Err(StoreError::NotFound(format!("share link {id}"))) }
    }

    /// Lists the share links of `session`, oldest first. The result never carries a token hash.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::SessionNotFound`] for an unknown session, or a database error.
    pub fn list_shares(&self, session: &SessionId) -> Result<Vec<ShareSummary>, StoreError> {
        let conn = self.conn()?;
        require_session(&conn, session)?;
        let rows: Vec<(String, i64, i64, Option<i64>, i64)> = conn
            .prepare_cached(
                "SELECT id, created_at_ms, expires_at_ms, revoked_at_ms, views FROM share_links
                 WHERE session_id = ?1 ORDER BY created_at_ms ASC, id ASC",
            )?
            .query_map([session.as_str()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, created_at_ms, expires_at_ms, revoked_at_ms, views)| ShareSummary {
                id: ShareId::new(id),
                created_at_ms,
                expires_at_ms,
                revoked_at_ms,
                views: u32::try_from(views).unwrap_or(u32::MAX),
            })
            .collect())
    }
}
