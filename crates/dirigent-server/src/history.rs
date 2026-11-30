//! Cross-agent history (SES-02, SES-03): the server side of `dirigent-history`.
//!
//! [`HistoryHandle`] owns the service. It starts on its own thread, so the listener never waits for it; until it
//! is up the routes answer from an empty history. Changes reach clients as `GlobalEvent::HistoryChanged`, and the
//! sessions Dirigent drives are fed in by [`feed::hook`] after each turn and on close. History entries are listed
//! and searched here; opening one as a live session is a separate task (HI-H22b).

mod convert;
mod feed;
mod routes;
mod status;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use dirigent_history::{HistoryConfig, HistoryService, SourceEnv, SourceRegistry};
use dirigent_types::{AgentId, GlobalEvent};

use crate::config::ServerConfig;
use crate::hub::EventHub;

pub(crate) use feed::hook;
pub(crate) use routes::router;

/// What the server knows about one registered source before the service has scanned anything.
#[derive(Debug, Clone)]
pub(crate) struct SourceInfo {
    pub(crate) agent_id: AgentId,
    pub(crate) roots: Vec<String>,
}

/// The history service of this server, once it has started.
pub struct HistoryHandle {
    enabled: bool,
    service: OnceLock<HistoryService>,
    sources: OnceLock<Vec<SourceInfo>>,
    counts: status::CountCache,
}

impl HistoryHandle {
    /// Starts the service on its own thread when history is enabled in `config`. A failure to start is logged and
    /// leaves history empty; the server keeps running.
    #[must_use]
    pub fn spawn(config: &ServerConfig, hub: Arc<EventHub>) -> Arc<Self> {
        let handle = Arc::new(Self {
            enabled: config.history_enabled,
            service: OnceLock::new(),
            sources: OnceLock::new(),
            counts: status::CountCache::default(),
        });
        if !config.history_enabled {
            return handle;
        }
        let dir = config.history_dir();
        let env = config.history_env.clone().unwrap_or_else(SourceEnv::from_process);
        let starting = Arc::clone(&handle);
        let spawned = std::thread::Builder::new().name("history-start".into()).spawn(move || {
            let registry = SourceRegistry::with_builtin_sources(&env);
            let sources = registry
                .agent_ids()
                .into_iter()
                .map(|agent_id| {
                    let roots = registry.get(&agent_id).map_or_else(Vec::new, |source| {
                        source.watch_roots().iter().map(|root| root.display().to_string()).collect()
                    });
                    SourceInfo { agent_id, roots }
                })
                .collect();
            // Set once, by this thread only.
            drop(starting.sources.set(sources));
            match HistoryService::start(HistoryConfig::new(dir), registry) {
                Ok(service) => {
                    service.on_change(Box::new(move |revision| {
                        hub.publish_global(GlobalEvent::HistoryChanged { revision });
                    }));
                    drop(starting.service.set(service));
                }
                Err(err) => tracing::error!(error = %err, "the history service could not start"),
            }
        });
        if let Err(err) = spawned {
            tracing::error!(error = %err, "the history thread could not start");
        }
        handle
    }

    /// Whether history is switched on (`DIRIGENT_HISTORY` is not `0`).
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The running service; `None` while it starts, after a failed start and when history is disabled.
    #[must_use]
    pub fn service(&self) -> Option<&HistoryService> {
        self.service.get()
    }

    /// Waits until the service is up and has nothing queued. `false` on timeout or when it never starts.
    #[must_use]
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while self.enabled && self.service.get().is_none() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        self.service.get().is_some_and(|service| service.wait_idle(left))
    }
}
