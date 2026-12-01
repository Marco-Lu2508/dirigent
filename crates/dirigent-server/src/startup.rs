//! Start-up: the access token (generate once, store only the Argon2 hash) and recovery of sessions left busy by a
//! previous process.

use crate::auth::{AuthError, TOKEN_HASH_SETTING, hash_token, random_token, verify_token};
use crate::config::ServerConfig;
use crate::sessions::now_ms;
use dirigent_store::Store;
use dirigent_types::AgentId;

/// Errors of start-up.
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    /// The store could not be read or written.
    #[error("storage error during start-up: {0}")]
    Store(#[from] dirigent_store::StoreError),
    /// The token could not be hashed.
    #[error("token setup failed: {0}")]
    Auth(#[from] AuthError),
    /// The configured access token is shorter than [`MIN_TOKEN_LEN`] characters.
    #[error(
        "the configured access token must be at least {MIN_TOKEN_LEN} characters; unset it to generate one"
    )]
    TokenTooShort,
}

/// Shortest access token an operator may configure, in characters.
pub const MIN_TOKEN_LEN: usize = 16;

/// Ensures an access token hash is stored. With a configured token, the stored hash is replaced when it does not
/// match. Without one, a stored hash is kept; otherwise a token is generated, its hash stored, and the token
/// returned once so the caller can log the pairing URL.
///
/// An empty or whitespace-only configured token counts as not configured. A configured token shorter than
/// [`MIN_TOKEN_LEN`] characters is refused, so a weak or accidentally empty token never becomes the access token.
///
/// Returns `Some(token)` only when a new token was generated on this call.
///
/// # Errors
///
/// Fails if the configured token is too short, the store cannot be read or written, or the token cannot be hashed.
pub fn ensure_access_token(store: &Store, config: &ServerConfig) -> Result<Option<String>, StartupError> {
    let stored = store.get_setting(TOKEN_HASH_SETTING)?;
    let stored_phc = stored.as_ref().and_then(|v| v.as_str().map(str::to_owned));
    let configured = config.access_token.as_deref().filter(|token| !token.trim().is_empty());
    if let Some(configured) = configured {
        if configured.chars().count() < MIN_TOKEN_LEN {
            return Err(StartupError::TokenTooShort);
        }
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

/// Marks sessions left busy by a previous process as failed, except those of reattachable agents. Returns how many
/// changed. Idle sessions of the same agents stay Idle for the re-attach.
///
/// # Errors
///
/// Fails if the store cannot be written.
pub fn recover_sessions(store: &Store, reattachable: &[AgentId]) -> Result<usize, StartupError> {
    let now = now_ms();
    let busy = store.recover_after_restart(now, reattachable)?;
    store.detach_idle_sessions(now, reattachable)?;
    Ok(busy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::verify_token;

    fn store_in(dir: &tempfile::TempDir) -> Store {
        Store::open(&dir.path().join("t.sqlite3")).expect("store")
    }

    fn stored_phc(store: &Store) -> String {
        let value = store.get_setting(TOKEN_HASH_SETTING).expect("read").expect("present");
        value.as_str().expect("string").to_owned()
    }

    #[test]
    fn empty_configured_token_generates_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let mut config = ServerConfig::new(dir.path().to_path_buf());
        config.access_token = Some(String::new());
        let generated = ensure_access_token(&store, &config).expect("setup").expect("generated");
        assert!(verify_token(&generated, &stored_phc(&store)));
        assert!(!verify_token("", &stored_phc(&store)), "an empty token must never pair");
    }

    #[test]
    fn whitespace_configured_token_generates_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let mut config = ServerConfig::new(dir.path().to_path_buf());
        config.access_token = Some("   \t ".to_owned());
        assert!(ensure_access_token(&store, &config).expect("setup").is_some());
    }

    #[test]
    fn short_configured_token_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let mut config = ServerConfig::new(dir.path().to_path_buf());
        config.access_token = Some("x".repeat(MIN_TOKEN_LEN - 1));
        assert!(matches!(ensure_access_token(&store, &config), Err(StartupError::TokenTooShort)));
        assert!(store.get_setting(TOKEN_HASH_SETTING).expect("read").is_none(), "nothing stored on refusal");
    }

    #[test]
    fn configured_token_of_minimum_length_is_accepted_and_pairs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let token = "y".repeat(MIN_TOKEN_LEN);
        let mut config = ServerConfig::new(dir.path().to_path_buf());
        config.access_token = Some(token.clone());
        assert!(ensure_access_token(&store, &config).expect("setup").is_none(), "configured, not generated");
        assert!(verify_token(&token, &stored_phc(&store)));
    }

    #[test]
    fn verify_rejects_empty_token_even_against_hash_of_empty_string() {
        let phc = crate::auth::hash_token("").expect("hash");
        assert!(!verify_token("", &phc));
    }
}
