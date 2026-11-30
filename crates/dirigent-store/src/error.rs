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
    /// The database was migrated by a newer build than this one.
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew {
        /// Version recorded in the database.
        found: i64,
        /// Newest version this build knows.
        supported: i64,
    },
}
