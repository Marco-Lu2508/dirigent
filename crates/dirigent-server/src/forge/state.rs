//! Forge state of the server: the secret store that holds the forge tokens and the resolver that checks base URLs.
//! Tokens live only in the secret scope `forge:<id>`, name `token` (decision D3). The resolver is a seam: production
//! uses the system resolver, tests replace it through [`ForgeState::set_resolver`].

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use dirigent_forge::ForgeToken;
use dirigent_forge::base_url::{Resolved, Resolver};
use dirigent_forge::bucket::Bucket;
use dirigent_forge::client::new_poll_bucket;
use dirigent_forge::clock::{Clock, SystemClock};
use dirigent_store::{SecretError, SecretStore};
use dirigent_types::{ForgeConfig, ForgeId};

use super::poll::PollHandle;
use crate::error::HttpError;

/// Most repositories one forge may watch for polling. A repository beyond it is not polled; user calls still work.
pub const MAX_WATCHED_PER_FORGE: usize = 200;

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
    clock: RwLock<Arc<dyn Clock>>,
    watch: Mutex<HashMap<ForgeId, BTreeSet<(String, String)>>>,
    budgets: Mutex<HashMap<ForgeId, Bucket>>,
    polls: Mutex<HashMap<ForgeId, PollHandle>>,
    pickups: Mutex<HashMap<ForgeId, VecDeque<Duration>>>,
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
        Self {
            secrets,
            resolver: RwLock::new(Arc::new(SystemResolver)),
            clients: Mutex::new(HashMap::new()),
            clock: RwLock::new(SystemClock::shared()),
            watch: Mutex::new(HashMap::new()),
            budgets: Mutex::new(HashMap::new()),
            polls: Mutex::new(HashMap::new()),
            pickups: Mutex::new(HashMap::new()),
        }
    }

    /// The configuration and the validated address of a forge, when it is in the registry.
    #[must_use]
    pub fn entry(&self, id: &ForgeId) -> Option<(ForgeConfig, Resolved)> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned()
    }

    /// The ids of every registered forge, so secret redaction can enumerate their secret scopes.
    #[must_use]
    pub fn ids(&self) -> Vec<ForgeId> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).keys().cloned().collect()
    }

    /// Stores (or replaces) the configuration and the validated address of a forge.
    pub fn remember(&self, cfg: ForgeConfig, resolved: Resolved) {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).insert(cfg.id.clone(), (cfg, resolved));
    }

    /// Drops the registry entry, the watch set and the poll budget of a forge. No request can use them afterwards.
    pub fn forget(&self, id: &ForgeId) {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        self.watch.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        self.budgets.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        self.pickups.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
    }

    /// Takes one auto-pickup slot of a forge: at most `cap` slots in any one-hour window of `now` (the monotonic time of
    /// the injected clock). Returns `false` when the window is full; a refused slot is not counted.
    pub fn take_pickup_slot(&self, id: &ForgeId, now: Duration, cap: usize) -> bool {
        let window = Duration::from_secs(3600);
        let mut map = self.pickups.lock().unwrap_or_else(PoisonError::into_inner);
        let times = map.entry(id.clone()).or_default();
        while times.front().is_some_and(|first| now.saturating_sub(*first) >= window) {
            times.pop_front();
        }
        if times.len() >= cap {
            return false;
        }
        times.push_back(now);
        true
    }

    /// The clock of the forge clients and the poll loops.
    #[must_use]
    pub fn clock(&self) -> Arc<dyn Clock> {
        self.clock.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Replaces the clock. A test seam: a manual clock makes the poll intervals and the backoff deterministic.
    pub fn set_clock(&self, clock: Arc<dyn Clock>) {
        *self.clock.write().unwrap_or_else(PoisonError::into_inner) = clock;
    }

    /// Adds a repository to the watch set of a forge, so the poll loop fetches it. The set is in memory only and
    /// bounded by [`MAX_WATCHED_PER_FORGE`]: a repository beyond the bound is not polled (user calls still work).
    pub fn watch_repo(&self, id: &ForgeId, owner: &str, repo: &str) {
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        let set = watch.entry(id.clone()).or_default();
        let key = (owner.to_owned(), repo.to_owned());
        if set.len() < MAX_WATCHED_PER_FORGE || set.contains(&key) {
            set.insert(key);
        }
    }

    /// The repositories the poll loop of a forge fetches, in a stable order.
    #[must_use]
    pub fn watched(&self, id: &ForgeId) -> Vec<(String, String)> {
        self.watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map_or_else(Vec::new, |set| set.iter().cloned().collect())
    }

    /// The poll budget of a forge. One bucket per forge, shared by every poll client of that forge, so the hourly
    /// budget holds across ticks.
    #[must_use]
    pub fn poll_budget(&self, id: &ForgeId) -> Bucket {
        let clock = self.clock();
        self.budgets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.clone())
            .or_insert_with(|| new_poll_bucket(clock))
            .clone()
    }

    /// Stores the handle of the running poll task of a forge.
    pub fn put_poll(&self, id: ForgeId, handle: PollHandle) {
        self.polls.lock().unwrap_or_else(PoisonError::into_inner).insert(id, handle);
    }

    /// Takes the handle of the running poll task of a forge, when there is one.
    pub fn take_poll(&self, id: &ForgeId) -> Option<PollHandle> {
        self.polls.lock().unwrap_or_else(PoisonError::into_inner).remove(id)
    }

    /// Number of poll tasks that are registered and not yet stopped.
    #[must_use]
    pub fn poll_count(&self) -> usize {
        self.polls.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Stops every poll task and waits until each one has ended. No request goes out after this returns.
    pub async fn stop_all_polls(&self) {
        let handles: Vec<PollHandle> = self
            .polls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .map(|(_, handle)| handle)
            .collect();
        for handle in handles {
            handle.stop().await;
        }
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
