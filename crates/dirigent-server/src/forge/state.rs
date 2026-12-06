//! Forge state of the server: the secret store that holds the forge tokens and the resolver that checks base URLs.
//! Tokens live only in the secret scope `forge:<id>`, name `token` (decision D3). The resolver is a seam: production
//! uses the system resolver, tests replace it through [`ForgeState::set_resolver`].

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use dirigent_forge::ForgeToken;
use dirigent_forge::base_url::{Resolved, Resolver};
use dirigent_store::{SecretError, SecretStore};
use dirigent_types::{ForgeConfig, ForgeId};

use crate::error::HttpError;

/// Secret name of the forge token inside the scope `forge:<id>`.
pub const TOKEN_NAME: &str = "token";

/// The resolver type the forge state holds: shared, and usable from `spawn_blocking`.
pub type SharedResolver = Arc<dyn Resolver + Send + Sync>;

/// Secret scope of one forge.
#[must_use]
pub fn scope_of(id: &ForgeId) -> String {
    format!("forge:{}", id.as_str())
}

/// Resolves host names with the system resolver. Blocking: call it inside `spawn_blocking`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, io::Error> {
        Ok((host, port).to_socket_addrs()?.map(|addr| addr.ip()).collect())
    }
}

/// Shared forge state, held by `AppParts`. It keeps the validated configuration and address of each forge, never the
/// token: the token is read from the secret scope for each request.
pub struct ForgeState {
    secrets: Option<Arc<SecretStore>>,
    resolver: RwLock<SharedResolver>,
    clients: Mutex<HashMap<ForgeId, (ForgeConfig, Resolved)>>,
}

impl ForgeState {
    /// Opens the secret store below `data_dir` (key from `DIRIGENT_SECRET_KEY` or the key file). When the store
    /// cannot be opened the forge routes that need it answer 500; the error is logged without any value.
    #[must_use]
    pub fn open(data_dir: &Path) -> Self {
        let key = std::env::var("DIRIGENT_SECRET_KEY").ok();
        let secrets = match SecretStore::open(data_dir, key.as_deref()) {
            Ok(store) => Some(Arc::new(store)),
            Err(err) => {
                tracing::warn!(error = %err, "forge secrets store unavailable; forge tokens cannot be set");
                None
            }
        };
        Self { secrets, resolver: RwLock::new(Arc::new(SystemResolver)), clients: Mutex::new(HashMap::new()) }
    }

    /// The configuration and the validated address of a forge, when it is in the registry.
    #[must_use]
    pub fn entry(&self, id: &ForgeId) -> Option<(ForgeConfig, Resolved)> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned()
    }

    /// Stores (or replaces) the configuration and the validated address of a forge.
    pub fn remember(&self, cfg: ForgeConfig, resolved: Resolved) {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).insert(cfg.id.clone(), (cfg, resolved));
    }

    /// Drops the registry entry of a forge. No request can use it afterwards.
    pub fn forget(&self, id: &ForgeId) {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
    }

    /// The secret store, or an internal error when it could not be opened.
    ///
    /// # Errors
    /// [`HttpError::internal`] when the store is unavailable.
    pub fn secrets(&self) -> Result<Arc<SecretStore>, HttpError> {
        self.secrets.clone().ok_or_else(HttpError::internal)
    }

    /// The resolver that checks base URLs.
    #[must_use]
    pub fn resolver(&self) -> SharedResolver {
        self.resolver.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Replaces the resolver. A test seam: a fixed answer stands in for DNS.
    pub fn set_resolver(&self, resolver: SharedResolver) {
        *self.resolver.write().unwrap_or_else(PoisonError::into_inner) = resolver;
    }
}

/// Reads the token of a forge. `Ok(None)` when no token is stored. The value is never logged.
///
/// # Errors
/// [`HttpError::internal`] when the secret store cannot be read or the stored value is not UTF-8.
pub fn load_token(secrets: &SecretStore, id: &ForgeId) -> Result<Option<ForgeToken>, HttpError> {
    match secrets.get(&scope_of(id), TOKEN_NAME) {
        Ok(bytes) => {
            let text = std::str::from_utf8(&bytes).map_err(|_| HttpError::internal())?;
            Ok(Some(ForgeToken::from(text)))
        }
        Err(SecretError::NotFound) => Ok(None),
        Err(err) => {
            tracing::error!(error = %err, "could not read a forge token");
            Err(HttpError::internal())
        }
    }
}
