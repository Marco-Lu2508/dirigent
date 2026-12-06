//! Forge accounts (P4, PI10): the configured forge hosts, stored in `forge_accounts` (migration 0008).
//!
//! The token is never a column of this table (decision D3). It lives in the [`SecretStore`] under scope
//! `forge:<id>`, name `token`; [`has_token`] reads only the names stored under the scope.

use dirigent_types::{ForgeId, ForgeKind};
use rusqlite::params;

use crate::error::StoreError;
use crate::secrets::{SecretError, SecretStore};
use crate::sessions::{parse_snake, snake};
use crate::store::Store;

/// Secret name of the forge token inside the scope `forge:<id>`.
const TOKEN_NAME: &str = "token";

/// One configured forge account. It carries no token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeAccount {
    /// Identifier of the account, unique within the store.
    pub id: ForgeId,
    /// Kind of forge.
    pub kind: ForgeKind,
    /// Base URL of the forge, already validated by the server before it is stored.
    pub base_url: String,
    /// Exact host names that may resolve to private addresses.
    pub allow_private_hosts: Vec<String>,
    /// Allows `http://` to loopback addresses only.
    pub allow_insecure_loopback: bool,
    /// Pages fetched per list request.
    pub max_pages: u32,
    /// Creation time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
}

/// Forge account reads and writes of a [`Store`]. Obtain it with [`Store::forge_accounts`].
#[derive(Debug, Clone, Copy)]
pub struct ForgeAccounts<'a> {
    store: &'a Store,
}

impl Store {
    /// The forge accounts of this store.
    #[must_use]
    pub fn forge_accounts(&self) -> ForgeAccounts<'_> {
        ForgeAccounts { store: self }
    }
}

/// Whether a forge token is stored for `id`. Reads only the secret names under the scope, never the value.
///
/// # Errors
///
/// Returns a [`SecretError`] if the secrets file cannot be read or is malformed.
pub fn has_token(secrets: &SecretStore, id: &ForgeId) -> Result<bool, SecretError> {
    let scope = format!("forge:{}", id.as_str());
    Ok(secrets.names(&scope)?.iter().any(|name| name == TOKEN_NAME))
}

/// A row as read from the database, before its typed fields are parsed.
type RawAccount = (String, String, String, String, bool, i64, i64);

/// Turns a stored row back into a [`ForgeAccount`]. Rows are written only from valid accounts, so a failure
/// here means the database was changed by hand; it is reported instead of hidden.
fn decode(raw: RawAccount) -> Result<ForgeAccount, StoreError> {
    let (id, kind, base_url, hosts, insecure, max_pages, created_at_ms) = raw;
    Ok(ForgeAccount {
        id: ForgeId::parse(&id)
            .map_err(|err| StoreError::Rejected(format!("stored forge id is invalid: {err}")))?,
        kind: parse_snake(&kind)?,
        base_url,
        allow_private_hosts: serde_json::from_str(&hosts)?,
        allow_insecure_loopback: insecure,
        max_pages: u32::try_from(max_pages)
            .map_err(|_| StoreError::Rejected("stored max_pages is out of range".to_owned()))?,
        created_at_ms,
    })
}

impl ForgeAccounts<'_> {
    /// Stores a new forge account. The token is not part of the account; set it in the [`SecretStore`].
    ///
    /// # Errors
    ///
    /// Returns a database error if the id is already used or the row cannot be written.
    pub fn insert(&self, account: &ForgeAccount) -> Result<(), StoreError> {
        let hosts = serde_json::to_string(&account.allow_private_hosts)?;
        let conn = self.store.conn()?;
        conn.prepare_cached(
            "INSERT INTO forge_accounts (id, kind, base_url, allow_private_hosts, allow_insecure_loopback,
                                         max_pages, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?
        .execute(params![
            account.id.as_str(),
            snake(&account.kind)?,
            account.base_url,
            hosts,
            account.allow_insecure_loopback,
            i64::from(account.max_pages),
            account.created_at_ms,
        ])?;
        Ok(())
    }

    /// Lists every forge account, oldest first.
    ///
    /// # Errors
    ///
    /// Returns a database error if the table cannot be read, or a rejection if a stored row is invalid.
    pub fn list(&self) -> Result<Vec<ForgeAccount>, StoreError> {
        let conn = self.store.conn()?;
        let rows: Vec<RawAccount> = conn
            .prepare_cached(
                "SELECT id, kind, base_url, allow_private_hosts, allow_insecure_loopback, max_pages, created_at_ms
                 FROM forge_accounts ORDER BY created_at_ms ASC, id ASC",
            )?
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?))
            })?
            .collect::<Result<_, _>>()?;
        rows.into_iter().map(decode).collect()
    }

    /// Removes the account row. The token is not touched here: delete it with [`SecretStore::delete`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if no account has the id, or a database error.
    pub fn remove(&self, id: &ForgeId) -> Result<(), StoreError> {
        let conn = self.store.conn()?;
        let changed =
            conn.prepare_cached("DELETE FROM forge_accounts WHERE id = ?1")?.execute([id.as_str()])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("forge account {}", id.as_str())));
        }
        Ok(())
    }
}
