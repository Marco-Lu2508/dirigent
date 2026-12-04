//! What the service constructor builds: the download and install machinery from the settings, and the entries.

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_acp::AcpProbe;
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, Installer, Mirror, Preflight, ProbeRunner, Resolver,
    RuntimeMode, Runtimes,
};
use dirigent_store::Store;
use dirigent_types::{AgentId, AgentSource, AgentSpec};

use super::{CatalogOptions, DEFAULT_NPM_REGISTRY, DEFAULT_PYPI_INDEX, Entry, default_state, ops, registry};
use crate::catalog::secrets::ServerSecrets;
use crate::config::ServerConfig;

/// What the constructor builds before it has the entries.
pub(crate) struct Parts {
    pub(crate) installer: Arc<Installer>,
    pub(crate) resolver: Arc<Resolver>,
    pub(crate) preflight: Arc<Preflight>,
    /// The downloader of the install machinery (cache, seed directories, mirror); `dirigent agents prefetch` uses it.
    pub(crate) downloader: Arc<Downloader>,
    pub(super) probe: Arc<dyn ProbeRunner>,
    pub(super) registry_cfg: (PathBuf, String),
    pub(super) npm_registry: String,
    pub(super) pypi_index: String,
}

impl Parts {
    pub(crate) fn build(
        config: &ServerConfig,
        store: &Store,
        options: &CatalogOptions,
        secrets: &Arc<ServerSecrets>,
    ) -> Self {
        let text =
            |key: &str| store.get_setting(key).ok().flatten().and_then(|v| v.as_str().map(str::to_owned));
        let mut seeds: Vec<PathBuf> = config.seed_dirs.clone();
        if let Ok(Some(serde_json::Value::Array(more))) = store.get_setting("catalog.seed_dirs") {
            seeds.extend(more.iter().filter_map(|v| v.as_str().map(PathBuf::from)));
        }
        let mut policy = DownloadPolicy::default();
        if let Ok(Some(limit)) =
            store.get_setting("catalog.max_download_bytes").map(|v| v.and_then(|v| v.as_u64()))
        {
            policy.max_bytes = limit;
        }
        // `catalog.mirror` is an object of `from -> to` URL prefixes plus an optional `allow_http` boolean. The
        // boolean lets plain http reach loopback and private hosts (the conformance suite uses it for fixtures).
        let (rewrites, allow_http) = match store.get_setting("catalog.mirror") {
            Ok(Some(serde_json::Value::Object(map))) => {
                let allow_http = map.get("allow_http").and_then(serde_json::Value::as_bool).unwrap_or(false);
                let rewrites = map
                    .iter()
                    .filter(|(key, _)| key.as_str() != "allow_http")
                    .filter_map(|(from, to)| Some((from.clone(), to.as_str()?.to_owned())))
                    .collect();
                (rewrites, allow_http)
            }
            _ => (Vec::new(), false),
        };
        policy.allow_insecure_loopback = allow_http;
        let mirror = Mirror { rewrites, allow_http };
        let installer_dir = config.data_dir.clone();
        let mode = if text("catalog.runtimes").as_deref() == Some("system") {
            RuntimeMode::System
        } else {
            RuntimeMode::Managed
        };
        let downloader = Arc::new(Downloader::new(
            installer_dir.join("cache").join("downloads"),
            policy,
            mirror,
            seeds.clone(),
        ));
        let mut runtimes = Runtimes::new(
            installer_dir.join("runtimes"),
            Arc::new(Catalog::builtin().clone()),
            Arc::clone(&downloader),
            mode,
        );
        let mut resolver = Resolver::new();
        if let Some(path) = &options.search_path {
            runtimes = runtimes.with_system_path(path.clone());
            resolver = resolver.with_search_path(path.clone());
        }
        let runtimes = Arc::new(runtimes);
        let resolver = Arc::new(resolver);
        let npm_registry = options.npm_registry.clone().unwrap_or_else(|| DEFAULT_NPM_REGISTRY.to_owned());
        let env = InstallEnv {
            data_dir: installer_dir.clone(),
            registry: npm_registry.clone(),
            runtimes: Arc::clone(&runtimes),
            npm_program: None,
            home: None,
        };
        let installer = Arc::new(Installer::new(env, Arc::clone(&resolver), seeds));
        let probe: Arc<dyn ProbeRunner> = options.probe.clone().unwrap_or_else(|| Arc::new(AcpProbe));
        let mut preflight =
            Preflight::new(Arc::clone(&installer), Arc::clone(&resolver), runtimes, Arc::clone(&probe))
                .with_secrets(Arc::clone(secrets) as Arc<dyn dirigent_catalog::SecretResolver>);
        if let Some(path) = &options.search_path {
            preflight = preflight.with_search_path(path.clone());
        }
        let url = options
            .registry_url
            .clone()
            .or_else(|| text("catalog.registry_url"))
            .unwrap_or_else(|| registry::DEFAULT_REGISTRY_URL.to_owned());
        let registry_cfg = (installer_dir.join("cache").join("registry"), url);
        Self {
            installer,
            resolver,
            preflight: Arc::new(preflight),
            downloader,
            probe,
            registry_cfg,
            npm_registry,
            pypi_index: options.pypi_index.clone().unwrap_or_else(|| DEFAULT_PYPI_INDEX.to_owned()),
        }
    }
}

/// The entries at start: built-ins, then the agents file's, then the user's. An agents-file entry that takes a
/// built-in's id or alias is dropped with a warning, so ids stay unique.
pub(crate) fn load_entries(store: &Store, file_agents: Vec<AgentSpec>) -> Vec<Entry> {
    let state_of = |id: &AgentId| match store.agent_state(id) {
        Ok(state) => state.unwrap_or_else(default_state),
        Err(err) => {
            tracing::error!(agent = %id, error = %err, "could not read the agent's overrides");
            default_state()
        }
    };
    let mut entries: Vec<Entry> = Catalog::builtin()
        .agents()
        .iter()
        .map(|spec| Entry::new(spec.clone(), state_of(&spec.id), false))
        .collect();
    let add = |entries: &mut Vec<Entry>, spec: AgentSpec, editable: bool| {
        if ops::name_taken(entries, &spec) {
            tracing::warn!(agent = %spec.id, "agent id is already taken; entry ignored");
            return;
        }
        let state = state_of(&spec.id);
        entries.push(Entry::new(spec, state, editable));
    };
    for mut spec in file_agents {
        spec.source = AgentSource::File;
        add(&mut entries, spec, false);
    }
    match store.list_agent_defs() {
        Ok(rows) => rows.into_iter().for_each(|row| add(&mut entries, row.spec, true)),
        Err(err) => tracing::error!(error = %err, "could not read the stored agents"),
    }
    entries
}
