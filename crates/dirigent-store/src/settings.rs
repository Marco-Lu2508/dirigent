//! Settings: small JSON values stored by key.

use rusqlite::{OptionalExtension, params};

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Returns the value stored under `key`, or `None` if there is none.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or the stored value is not valid JSON.
    pub fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>, StoreError> {
        let conn = self.conn()?;
        let raw = conn
            .prepare_cached("SELECT value FROM settings WHERE key = ?1")?
            .query_row([key], |row| row.get::<_, String>(0))
            .optional()?;
        raw.map(|text| serde_json::from_str(&text).map_err(StoreError::from)).transpose()
    }

    /// Stores `value` under `key`, replacing any previous value.
    ///
    /// # Errors
    ///
    /// Fails if the value cannot be serialised or the database cannot be written.
    pub fn set_setting(&self, key: &str, value: &serde_json::Value) -> Result<(), StoreError> {
        let text = serde_json::to_string(value)?;
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )?
        .execute(params![key, text])?;
        Ok(())
    }
}
