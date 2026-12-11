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

/// Settings key of the fingerprint that pairs the stored Argon2 hash with the token it was made from.
const TOKEN_FINGERPRINT_SETTING: &str = "auth.token_fingerprint";

/// SHA-256 of the configured token bound to the stored hash string, as hex. Binding the hash makes the fingerprint
/// stale whenever the hash is replaced (a rotated token through the CLI), so a replaced hash is never trusted.
fn token_fingerprint(token: &str, phc: Option<&str>) -> String {
    crate::auth::sha256_hex(&format!("dirigent-token-fingerprint-v1\n{token}\n{}", phc.unwrap_or("")))
}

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
        // Checking the configured token against the stored Argon2 hash costs about 35 ms of CPU (19 MiB, two passes),
        // and it ran on every start only to learn that nothing changed. The stored hash is paired with a SHA-256
        // fingerprint of the token it was made from: the same token with the same hash needs no Argon2 run. The
        // fingerprint cannot let anything pair: pairing still verifies the submitted token against the Argon2 hash. A
        // changed or missing fingerprint, or a changed hash, takes the full path below.
        let fingerprint = token_fingerprint(configured, stored_phc.as_deref());
        let stored_fingerprint = store.get_setting(TOKEN_FINGERPRINT_SETTING)?;
        let unchanged = stored_phc.is_some()
            && stored_fingerprint.as_ref().and_then(serde_json::Value::as_str) == Some(fingerprint.as_str());
        if unchanged {
            return Ok(None);
        }
        let matches = stored_phc.as_deref().is_some_and(|phc| verify_token(configured, phc));
        let phc = if matches {
            stored_phc.unwrap_or_default()
        } else {
            let phc = hash_token(configured)?;
            store.set_setting(TOKEN_HASH_SETTING, &serde_json::Value::String(phc.clone()))?;
            // The credential changed under the stored fingerprint: browser sessions were paired with the old
            // token, so they die with it — the same rule as the CLI rotation.
            let revoked = store.delete_all_auth_sessions()?;
            tracing::info!(target: "audit", op = "token.rotate", revoked_sessions = revoked, "configured token replaced the stored credential; browser sessions revoked");
            phc
        };
        let fingerprint = token_fingerprint(configured, Some(&phc));
        store.set_setting(TOKEN_FINGERPRINT_SETTING, &serde_json::Value::String(fingerprint))?;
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

    const TOKEN: &str = "a-configured-token-of-enough-length";

    fn configured(dir: &tempfile::TempDir, token: &str) -> ServerConfig {
        let mut config = ServerConfig::new(dir.path().to_path_buf());
        config.access_token = Some(token.to_owned());
        config
    }

    /// The restart with the same token takes the fast path: nothing is hashed, nothing is rewritten, and the token
    /// still pairs against the stored hash.
    #[test]
    fn a_restart_with_the_same_token_does_not_touch_the_stored_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let config = configured(&dir, TOKEN);
        assert!(ensure_access_token(&store, &config).expect("first start").is_none());
        let first = stored_phc(&store);
        assert!(verify_token(TOKEN, &first));
        assert!(ensure_access_token(&store, &config).expect("restart").is_none());
        assert_eq!(
            stored_phc(&store),
            first,
            "the hash (and its salt) must not be recomputed on a plain restart"
        );
    }

    /// A different configured token replaces the hash, so the old one stops pairing.
    #[test]
    fn a_changed_token_replaces_the_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        ensure_access_token(&store, &configured(&dir, TOKEN)).expect("first start");
        let first = stored_phc(&store);
        let other = "another-configured-token-long-enough";
        ensure_access_token(&store, &configured(&dir, other)).expect("changed token");
        let second = stored_phc(&store);
        assert_ne!(second, first);
        assert!(verify_token(other, &second));
        assert!(!verify_token(TOKEN, &second), "the old token must no longer pair");
    }

    /// The security case: the hash is replaced behind the server's back (the CLI rotates the token) while the old
    /// fingerprint stays. The configured token no longer matches the new hash, so the start must replace the hash
    /// again from the configured token, never trust the stale fingerprint.
    #[test]
    fn a_hash_replaced_outside_does_not_survive_a_stale_fingerprint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let config = configured(&dir, TOKEN);
        ensure_access_token(&store, &config).expect("first start");
        let rotated = crate::cli::rotate_token(&store).expect("rotate");
        assert!(verify_token(&rotated, &stored_phc(&store)));
        assert!(!verify_token(TOKEN, &stored_phc(&store)));
        ensure_access_token(&store, &config).expect("restart with the configured token");
        assert!(
            verify_token(TOKEN, &stored_phc(&store)),
            "the configured token must win again after the restart"
        );
    }

    /// A store written before the fingerprint existed has a hash and no fingerprint: the first start verifies once,
    /// writes the fingerprint, and keeps the hash.
    #[test]
    fn a_store_without_a_fingerprint_is_upgraded_in_place() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = store_in(&dir);
        let phc = hash_token(TOKEN).expect("hash");
        store.set_setting(TOKEN_HASH_SETTING, &serde_json::Value::String(phc.clone())).expect("old store");
        ensure_access_token(&store, &configured(&dir, TOKEN)).expect("start");
        assert_eq!(stored_phc(&store), phc, "a matching hash is kept");
        assert!(store.get_setting(TOKEN_FINGERPRINT_SETTING).expect("read").is_some(), "fingerprint written");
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
