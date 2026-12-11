//! Browser sessions: the server-side half of cookie authentication. Only token hashes are stored.

use rusqlite::{OptionalExtension, params};

use crate::error::StoreError;
use crate::store::Store;

/// A browser login. The bearer token itself is never stored; only its hash is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSession {
    /// Hash of the bearer token that identifies this session.
    pub token_hash: String,
    /// Token the browser must echo back on state-changing requests.
    pub csrf_token: String,
    /// Creation time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Expiry time, milliseconds since the Unix epoch.
    pub expires_at_ms: i64,
    /// Time of the last request that used the session.
    pub last_seen_ms: i64,
}

impl Store {
    /// Creates a browser session that expires `ttl_ms` milliseconds after `now_ms`.
    ///
    /// # Errors
    ///
    /// Fails if the token hash is already stored or the database cannot be written.
    pub fn create_auth_session(
        &self,
        token_hash: &str,
        csrf_token: &str,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO auth_sessions (token_hash, csrf_token, created_at_ms, expires_at_ms, last_seen_ms)
             VALUES (?1, ?2, ?3, ?4, ?3)",
        )?
        .execute(params![token_hash, csrf_token, now_ms, now_ms.saturating_add(ttl_ms)])?;
        Ok(())
    }

    /// Returns the browser session for a token hash, or `None` if it is unknown or expired at `now_ms`.
    ///
    /// A session is valid while `now_ms` is strictly before its `expires_at_ms`.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn get_auth_session(&self, token_hash: &str, now_ms: i64) -> Result<Option<AuthSession>, StoreError> {
        let conn = self.conn()?;
        let session = conn
            .prepare_cached(
                "SELECT token_hash, csrf_token, created_at_ms, expires_at_ms, last_seen_ms
                 FROM auth_sessions WHERE token_hash = ?1 AND expires_at_ms > ?2",
            )?
            .query_row(params![token_hash, now_ms], |row| {
                Ok(AuthSession {
                    token_hash: row.get(0)?,
                    csrf_token: row.get(1)?,
                    created_at_ms: row.get(2)?,
                    expires_at_ms: row.get(3)?,
                    last_seen_ms: row.get(4)?,
                })
            })
            .optional()?;
        Ok(session)
    }

    /// Records that a browser session was used at `now_ms`. Unknown hashes are ignored.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn touch_auth_session(&self, token_hash: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn()?;
        conn.prepare_cached("UPDATE auth_sessions SET last_seen_ms = ?1 WHERE token_hash = ?2")?
            .execute(params![now_ms, token_hash])?;
        Ok(())
    }

    /// Removes a browser session, for example on logout. Unknown hashes are ignored.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn delete_auth_session(&self, token_hash: &str) -> Result<(), StoreError> {
        let conn = self.conn()?;
        conn.prepare_cached("DELETE FROM auth_sessions WHERE token_hash = ?1")?.execute([token_hash])?;
        Ok(())
    }

    /// Deletes every browser session. Returns how many were removed.
    ///
    /// Rotation revokes the credential every live session was paired with: Dirigent keeps a single operator
    /// credential, so every stored session belongs to the credential being replaced and none may survive it.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn delete_all_auth_sessions(&self) -> Result<usize, StoreError> {
        let conn = self.conn()?;
        let removed = conn.prepare_cached("DELETE FROM auth_sessions")?.execute([])?;
        Ok(removed)
    }

    /// Deletes every browser session that has expired by `now_ms`. Returns how many were removed.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn purge_expired_auth_sessions(&self, now_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn()?;
        let removed =
            conn.prepare_cached("DELETE FROM auth_sessions WHERE expires_at_ms <= ?1")?.execute([now_ms])?;
        Ok(removed)
    }
}
