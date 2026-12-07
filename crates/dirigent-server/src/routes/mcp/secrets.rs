//! The server's [`SecretResolver`]: `secret://<name>` is the entry `<name>` in scope [`SECRET_SCOPE`] of the real
//! encrypted [`SecretStore`]. A value is read when a server starts and nowhere else.

use std::path::Path;

use dirigent_drivers::mcp::{McpError, SecretResolver, SecretValue};
use dirigent_store::{SecretError, SecretStore};
use dirigent_types::SecretRef;
use dirigent_types::mcp::SECRET_PREFIX;

/// The scope of the secret store that holds the values behind MCP `secret://` references.
pub const SECRET_SCOPE: &str = "mcp";

/// Resolves MCP secret references through a [`SecretStore`].
pub struct StoreResolver {
    store: SecretStore,
}

impl StoreResolver {
    /// Opens the store below `data_dir` (key from `DIRIGENT_SECRET_KEY` or the key file).
    pub fn open(data_dir: &Path) -> Result<Self, McpError> {
        let key = std::env::var("DIRIGENT_SECRET_KEY").ok();
        match SecretStore::open(data_dir, key.as_deref()) {
            Ok(store) => Ok(Self { store }),
            Err(error) => {
                tracing::error!(error = %error, "secret store unavailable for MCP");
                Err(McpError::Secret("the secret store is not available".to_owned()))
            }
        }
    }
}

impl SecretResolver for StoreResolver {
    fn resolve(&self, reference: &SecretRef) -> Result<SecretValue, McpError> {
        reference.validate().map_err(|e| McpError::Invalid(e.0))?;
        let name = reference.0.strip_prefix(SECRET_PREFIX).unwrap_or_default();
        match self.store.get(SECRET_SCOPE, name) {
            Ok(bytes) => Ok(SecretValue::new(bytes.to_vec())),
            Err(SecretError::NotFound) => Err(McpError::Secret("a referenced secret is not set".to_owned())),
            Err(error) => {
                tracing::error!(error = %error, "reading an MCP secret failed");
                Err(McpError::Secret("a referenced secret could not be read".to_owned()))
            }
        }
    }
}
