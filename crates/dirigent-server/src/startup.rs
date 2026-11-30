//! Start-up: the access token (generate once, store only the Argon2 hash) and recovery of sessions left busy by a
//! previous process.

use crate::auth::{AuthError, TOKEN_HASH_SETTING, hash_token, random_token, verify_token};
use crate::config::ServerConfig;
use crate::sessions::now_ms;
use dirigent_store::Store;

/// Errors of start-up.
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    /// The store could not be read or written.
    #[error("storage error during start-up: {0}")]
    Store(#[from] dirigent_store::StoreError),
    /// The token could not be hashed.
    #[error("token setup failed: {0}")]
    Auth(#[from] AuthError),
}

/// Ensures an access token hash is stored. With a configured token, the stored hash is replaced when it does not
/// match. Without one, a stored hash is kept; otherwise a token is generated, its hash stored, and the token
/// returned once so the caller can log the pairing URL.
///
/// Returns `Some(token)` only when a new token was generated on this call.
///
/// # Errors
///
/// Fails if the store cannot be read or written, or the token cannot be hashed.
pub fn ensure_access_token(store: &Store, config: &ServerConfig) -> Result<Option<String>, StartupError> {
    let stored = store.get_setting(TOKEN_HASH_SETTING)?;
    let stored_phc = stored.as_ref().and_then(|v| v.as_str().map(str::to_owned));
    if let Some(configured) = &config.access_token {
        let matches = stored_phc.as_deref().is_some_and(|phc| verify_token(configured, phc));
        if !matches {
            let phc = hash_token(configured)?;
            store.set_setting(TOKEN_HASH_SETTING, &serde_json::Value::String(phc))?;
        }
        return Ok(None);
    }
    if stored_phc.is_some() {
        return Ok(None);
    }
    let generated = random_token();
    let phc = hash_token(&generated)?;
    store.set_setting(TOKEN_HASH_SETTING, &serde_json::Value::String(phc))?;
    Ok(Some(generated))
}

/// Marks sessions left busy by a previous process as failed. Returns how many changed.
///
/// # Errors
///
/// Fails if the store cannot be written.
pub fn recover_sessions(store: &Store) -> Result<usize, StartupError> {
    Ok(store.recover_after_restart(now_ms())?)
}
