//! Secret values of agents: the environment first (`DIRIGENT_SECRET_<AGENT>_<NAME>`), then the encrypted secrets
//! store (XChaCha20-Poly1305, key file mode 0600) of the data directory. A value never leaves this module except
//! through [`SecretResolver::get`], which the launch builder calls.

use std::path::Path;
use std::sync::Arc;

use dirigent_catalog::SecretResolver;
use dirigent_store::{SecretError, SecretStore};
use dirigent_types::AgentId;

/// The environment variable that holds secret `name` of `agent`: upper case, `-` becomes `_`.
#[must_use]
pub fn env_var_name(agent: &AgentId, name: &str) -> String {
    let clean = |text: &str| text.to_ascii_uppercase().replace('-', "_");
    format!("DIRIGENT_SECRET_{}_{}", clean(agent.as_str()), clean(name))
}

type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Resolves secrets for launches and stores the ones the user types into the agents page.
#[derive(Clone)]
pub struct ServerSecrets {
    store: Option<Arc<SecretStore>>,
    env: EnvLookup,
}

impl std::fmt::Debug for ServerSecrets {
    /// Prints nothing but the shape: no names, no values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerSecrets").field("store", &self.store.is_some()).finish_non_exhaustive()
    }
}

impl ServerSecrets {
    /// Opens the secrets store below `data_dir` (key from `DIRIGENT_SECRET_KEY` or `<data_dir>/secrets/key`) and
    /// reads the process environment. When the store cannot be opened, only the environment is used; the error is
    /// logged without any value.
    #[must_use]
    pub fn open(data_dir: &Path) -> Self {
        let key = std::env::var("DIRIGENT_SECRET_KEY").ok();
        let store = match SecretStore::open(data_dir, key.as_deref()) {
            Ok(store) => Some(Arc::new(store)),
            Err(err) => {
                tracing::warn!(error = %err, "secrets store unavailable; only the environment supplies secrets");
                None
            }
        };
        Self { store, env: Arc::new(|name| std::env::var(name).ok()) }
    }

    /// Like [`ServerSecrets::open`] with the given environment lookup instead of the process's. A test seam.
    #[must_use]
    pub fn with_env(data_dir: &Path, env: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        let store = SecretStore::open(data_dir, None).ok().map(Arc::new);
        Self { store, env: Arc::new(env) }
    }

    /// Stores a value under the agent's scope.
    ///
    /// # Errors
    ///
    /// Fails when the store is unavailable or the value cannot be written. The message holds no value.
    pub fn put(&self, agent: &AgentId, name: &str, value: &str) -> Result<(), SecretError> {
        self.store.as_ref().ok_or(SecretError::Malformed)?.put(agent.as_str(), name, value.as_bytes())
    }

    /// Removes every stored secret of an agent.
    pub fn delete_agent(&self, agent: &AgentId) {
        let Some(store) = &self.store else { return };
        for name in store.names(agent.as_str()).unwrap_or_default() {
            if let Err(err) = store.delete(agent.as_str(), &name) {
                tracing::warn!(agent = %agent, error = %err, "could not delete a stored secret");
            }
        }
    }
}

impl SecretResolver for ServerSecrets {
    fn get(&self, agent: &AgentId, name: &str) -> Option<String> {
        if let Some(value) = (self.env)(&env_var_name(agent, name)) {
            return Some(value);
        }
        let bytes = self.store.as_ref()?.get(agent.as_str(), name).ok()?;
        String::from_utf8(bytes.to_vec()).ok()
    }
}
