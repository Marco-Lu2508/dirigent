//! Errors returned by the store.

/// Everything that can go wrong in the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite reported an error.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A value could not be converted to or from JSON.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// An earlier operation panicked while it held the connection. The store stays unusable until it is reopened.
    #[error("store connection lock was poisoned by an earlier panic")]
    Poisoned,
    /// No session has the given identifier.
    #[error("session not found: {0}")]
    SessionNotFound(String),
    /// A requested row (queue item, attachment, project, script) does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The request clashes with stored state: a duplicate name or path, or a cap that is already reached.
    #[error("conflict: {0}")]
    Conflict(String),
    /// The request is refused by a rule of the store, such as a forbidden key in an audit payload.
    #[error("rejected: {0}")]
    Rejected(String),
    /// A database snapshot could not be created or verified (pre-migration snapshot, backup snapshot, health check).
    #[error("database snapshot failed: {0}")]
    Snapshot(String),
    /// The database was migrated by a newer build than this one.
    #[error(
        "database schema version {found} is newer than this build supports ({supported}); recovery: put back the \
         newest '<database>.pre-migration-*.sqlite3' snapshot next to the database (or restore a backup), or start a \
         newer Dirigent build. Do not edit the schema_version table by hand."
    )]
    SchemaTooNew {
        /// Version recorded in the database.
        found: i64,
        /// Newest version this build knows.
        supported: i64,
    },
}
