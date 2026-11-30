//! The [`Store`] handle: opening databases and guarding the connection.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::Connection;

use crate::error::StoreError;
use crate::migrations;

/// How long a statement waits for a lock held by another connection before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Durable state for Dirigent. `Send + Sync`; every method takes `&self`.
///
/// Calls are serialised through one connection. A call that fails with [`StoreError::Poisoned`] means an earlier
/// call panicked; reopen the store to recover.
#[derive(Debug)]
pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens the database at `path`, creating it if needed.
    ///
    /// Enables write-ahead logging, foreign keys and a busy timeout of five seconds, then applies any pending
    /// migrations. Opening an up-to-date database changes nothing.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be opened, a pragma or migration fails, or the database was written by a newer
    /// build ([`StoreError::SchemaTooNew`]).
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::from_connection(Connection::open(path)?)
    }

    /// Opens a new in-memory database with the same schema and pragmas. Its contents vanish with the store.
    ///
    /// # Errors
    ///
    /// Fails if SQLite cannot allocate the database or a migration fails.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrations::migrate(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// Locks the connection, turning a poisoned lock into [`StoreError::Poisoned`].
    pub(crate) fn conn(&self) -> Result<MutexGuard<'_, Connection>, StoreError> {
        self.conn.lock().map_err(|_| StoreError::Poisoned)
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    #[test]
    fn store_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Store>();
    }

    #[test]
    fn poisoned_lock_becomes_an_error_not_a_panic() -> Result<(), StoreError> {
        let store = Store::open_in_memory()?;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let _guard = store.conn.lock();
            panic!("simulated panic while holding the connection");
        }));
        assert!(outcome.is_err());
        assert!(matches!(store.get_setting("anything"), Err(StoreError::Poisoned)));
        Ok(())
    }
}
