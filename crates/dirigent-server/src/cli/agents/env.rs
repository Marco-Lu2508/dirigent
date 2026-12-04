//! What the `agents` subcommands work on: the catalog entries and the install machinery the server itself builds.

use std::sync::Arc;

use anyhow::Context;
use dirigent_catalog::{Catalog, Downloader, Installer, Preflight, Resolver, SecretResolver};
use dirigent_store::Store;
use dirigent_types::{AgentSpec, AgentState};

use super::AgentsArgs;
use crate::agents_config::{catalog_spec, load_agents};
use crate::catalog::CatalogOptions;
use crate::catalog::secrets::ServerSecrets;
use crate::catalog::service::parts::{Parts, load_entries};
use crate::config::ServerConfig;

/// The entries and the machinery one `dirigent agents` run works on. Tests build it from fixtures; the binary
/// builds it with [`AgentsEnv::open`], which reads the same settings the server does (`catalog.mirror`,
/// `catalog.seed_dirs`, `catalog.runtimes`, `DIRIGENT_SEED_DIR`).
pub struct AgentsEnv {
    /// Every entry with its overrides, in catalog order.
    pub entries: Vec<(AgentSpec, AgentState)>,
    /// Installs, activates and finds managed versions.
    pub installer: Arc<Installer>,
    /// Builds launch commands.
    pub resolver: Arc<Resolver>,
    /// Runs the health checks.
    pub preflight: Arc<Preflight>,
    /// The downloader of the installer: download cache, seed directories, mirror.
    pub downloader: Arc<Downloader>,
    /// The pinned runtimes (Node.js, uv) that `prefetch` fetches for npm and uv entries.
    pub runtime_catalog: Arc<Catalog>,
    /// Secret values for launches.
    pub secrets: Arc<dyn SecretResolver>,
}

impl AgentsEnv {
    /// Opens the data directory like the server does and builds the catalog's install machinery, without starting
    /// anything. Reads `catalog.*` settings from the database, so a mirror or seed directory the operator set
    /// through the API applies here too.
    ///
    /// # Errors
    ///
    /// Fails when the data directory, the database or the agents file cannot be used.
    pub fn open(args: &AgentsArgs) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&args.data_dir)
            .with_context(|| format!("cannot create data directory {}", args.data_dir.display()))?;
        let mut config = ServerConfig::new(args.data_dir.clone());
        config.seed_dirs.clone_from(&args.seed_dir);
        let store = Store::open(&config.database_path()).context("cannot open the database")?;
        let agents_path = args.agents.clone().unwrap_or_else(|| args.data_dir.join("agents.toml"));
        let file_agents = load_agents(&agents_path)
            .context("cannot load the agents file")?
            .unwrap_or_default()
            .iter()
            .map(catalog_spec)
            .collect();
        let secrets = Arc::new(ServerSecrets::open(&args.data_dir));
        let parts = Parts::build(&config, &store, &CatalogOptions::default(), &secrets);
        let entries = load_entries(&store, file_agents).into_iter().map(|e| (e.spec, e.state)).collect();
        Ok(Self {
            entries,
            installer: parts.installer,
            resolver: parts.resolver,
            preflight: parts.preflight,
            downloader: parts.downloader,
            runtime_catalog: Arc::new(Catalog::builtin().clone()),
            secrets,
        })
    }

    /// The entry with this id.
    ///
    /// # Errors
    ///
    /// Fails for an unknown id.
    pub fn find(&self, id: &str) -> anyhow::Result<&(AgentSpec, AgentState)> {
        self.entries
            .iter()
            .find(|(spec, _)| spec.id.as_str() == id)
            .with_context(|| format!("unknown agent `{id}`; `dirigent agents list` shows the ids"))
    }

    /// The entries a command names: all of them, or the listed ids in the order given.
    ///
    /// # Errors
    ///
    /// Fails when both or neither of `all` and `ids` are given, or an id is unknown.
    pub fn select(&self, all: bool, ids: &[String]) -> anyhow::Result<Vec<&(AgentSpec, AgentState)>> {
        match (all, ids.is_empty()) {
            (true, false) => anyhow::bail!("give agent ids or --all, not both"),
            (false, true) => anyhow::bail!("name at least one agent, or pass --all"),
            (true, true) => Ok(self.entries.iter().collect()),
            (false, false) => ids.iter().map(|id| self.find(id)).collect(),
        }
    }
}
