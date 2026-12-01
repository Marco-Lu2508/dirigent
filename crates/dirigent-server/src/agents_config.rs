//! Agent configuration: the agents file (TOML), the built-in entries used without one, and the preflight check that
//! decides whether an agent is available.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_acp::AgentCommand;
use dirigent_drivers::AgentDriver;
use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
use dirigent_prime::SpawnPolicy;
use dirigent_types::{AgentId, AgentInfo, AgentProtocol};
use serde::Deserialize;

mod hermes;
mod prime;

pub use hermes::{HermesSpec, build_hermes_drivers};
pub use prime::{PrimeSpec, build_prime_drivers};

/// File name of the demo agent binary. The server expects it next to its own executable.
pub const FAKE_AGENT_BINARY: &str = "dirigent-fake-agent";

/// Errors while reading or validating the agents file.
#[derive(Debug, thiserror::Error)]
pub enum AgentsConfigError {
    /// The file exists but cannot be read.
    #[error("cannot read agents file {path}: {source}")]
    Read {
        /// The file that failed.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// The file is not valid TOML for the agents schema, or an entry is invalid.
    #[error("invalid agents file: {0}")]
    Invalid(String),
}

/// One validated agent entry, before preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSpec {
    /// Stable identifier, unique within the file.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Executable to start.
    pub command: String,
    /// Arguments, passed unchanged.
    pub args: Vec<String>,
    /// Environment variables added to the agent process.
    pub env: Vec<(String, String)>,
    /// Optional one-line description.
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    agent: Vec<RawEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    id: String,
    name: Option<String>,
    protocol: String,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    description: Option<String>,
    // The keys below are for `protocol = "hermes"` only.
    program: Option<String>,
    home: Option<PathBuf>,
    profiles: Option<hermes::RawProfiles>,
    warm_spare: Option<bool>,
    container: Option<String>,
    remote: Option<hermes::RawRemote>,
    // The `prime.*` table: for `protocol = "prime"` only.
    prime: Option<prime::RawPrime>,
}

impl RawEntry {
    /// The Hermes-only keys, moved out of the entry.
    fn take_hermes(&mut self) -> hermes::RawHermes {
        hermes::RawHermes {
            program: self.program.take(),
            home: self.home.take(),
            profiles: self.profiles.take(),
            warm_spare: self.warm_spare.take(),
            container: self.container.take(),
            remote: self.remote.take(),
        }
    }
}

/// Parses and validates the text of an agents file and returns its `acp` entries; the `hermes` entries are checked
/// too and come from [`parse_hermes_agents`].
///
/// # Errors
///
/// Fails on TOML syntax errors, unknown keys, an unsupported `protocol`, an empty or malformed `id`, an empty
/// `name` or `command`, a duplicate `id`, or a Hermes-only key on an `acp` entry.
pub fn parse_agents(text: &str) -> Result<Vec<AgentSpec>, AgentsConfigError> {
    parse_entries(text).map(|parsed| parsed.acp)
}

/// The `protocol = "hermes"` entries of an agents file: one Hermes installation each, with `program` (default
/// `hermes`), `home`, `profiles` (`"all"` or a list), `warm_spare`, and either `container` or an `[agent.remote]`
/// table with `ssh`, `program`, `known_hosts` and `control_dir`.
///
/// # Errors
///
/// Fails like [`parse_agents`], and on a `profiles` value that is neither `"all"` nor a list.
pub fn parse_hermes_agents(text: &str) -> Result<Vec<HermesSpec>, AgentsConfigError> {
    parse_entries(text).map(|parsed| parsed.hermes)
}

/// Reads the `hermes` entries of the agents file at `path`; a missing file has none.
///
/// # Errors
///
/// Fails if the file exists but cannot be read, or if its contents are invalid.
pub fn load_hermes_agents(path: &Path) -> Result<Vec<HermesSpec>, AgentsConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_hermes_agents(&text),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(source) => Err(AgentsConfigError::Read { path: path.to_path_buf(), source }),
    }
}

/// The `protocol = "prime"` entries of an agents file: one Prime daemon each, with the `prime.*` table.
///
/// # Errors
///
/// Fails like [`parse_agents`], and on a `prime.spawn` or `prime.telemetry` value outside its allowed set.
pub fn parse_prime_agents(text: &str) -> Result<Vec<PrimeSpec>, AgentsConfigError> {
    parse_entries(text).map(|parsed| parsed.prime)
}

/// The native Prime built-in: "Prime Agent (native)", id `prime`, started with `prime-agent` when no daemon answers.
#[must_use]
pub fn builtin_prime_specs() -> Vec<PrimeSpec> {
    vec![PrimeSpec {
        id: "prime".to_owned(),
        name: "Prime Agent (native)".to_owned(),
        description: Some("Prime Agent over its daemon protocol.".to_owned()),
        command: "prime-agent".to_owned(),
        socket: None,
        agent_dir: None,
        spawn: SpawnPolicy::IfAbsent,
        telemetry_off: false,
        env: Vec::new(),
    }]
}

/// Reads the `prime` entries of the agents file at `path`. A missing file means "not configured" and yields the
/// built-in native entry, as with the ACP built-ins.
///
/// # Errors
///
/// Fails if the file exists but cannot be read, or if its contents are invalid.
pub fn load_prime_agents(path: &Path) -> Result<Vec<PrimeSpec>, AgentsConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_prime_agents(&text),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(builtin_prime_specs()),
        Err(source) => Err(AgentsConfigError::Read { path: path.to_path_buf(), source }),
    }
}

/// The validated entries of one agents file, split by protocol.
struct Parsed {
    acp: Vec<AgentSpec>,
    hermes: Vec<HermesSpec>,
    prime: Vec<PrimeSpec>,
}

fn parse_entries(text: &str) -> Result<Parsed, AgentsConfigError> {
    let raw: RawFile = toml::from_str(text).map_err(|e| AgentsConfigError::Invalid(e.to_string()))?;
    let mut seen = HashSet::new();
    let mut specs = Vec::with_capacity(raw.agent.len());
    let mut hermes = Vec::new();
    let mut primes = Vec::new();
    for mut entry in raw.agent {
        validate_id(&entry.id)?;
        if !seen.insert(entry.id.clone()) {
            return Err(AgentsConfigError::Invalid(format!("duplicate agent id `{}`", entry.id)));
        }
        let hermes_keys = entry.take_hermes();
        let prime_keys = entry.prime.take();
        if prime_keys.is_some() && entry.protocol != "prime" {
            return Err(AgentsConfigError::Invalid(format!(
                "agent `{}`: the prime table is for protocol `prime`",
                entry.id
            )));
        }
        match entry.protocol.as_str() {
            "acp" => {}
            "hermes" => {
                hermes.push(hermes::validate(&entry.id, entry.description, entry.command, hermes_keys)?);
                continue;
            }
            "prime" => {
                if !hermes_keys.is_empty() {
                    return Err(AgentsConfigError::Invalid(format!(
                        "agent `{}`: program, home, profiles, warm_spare, container and remote are for protocol `hermes`",
                        entry.id
                    )));
                }
                let env = std::mem::take(&mut entry.env).into_iter().collect();
                primes.push(prime::validate(
                    &entry.id,
                    entry.name.take(),
                    entry.description.take(),
                    entry.command.take(),
                    env,
                    prime_keys.unwrap_or_default(),
                )?);
                continue;
            }
            other => {
                return Err(AgentsConfigError::Invalid(format!(
                    "agent `{}`: unsupported protocol `{other}` (only `acp`, `hermes` and `prime` are supported)",
                    entry.id
                )));
            }
        }
        if !hermes_keys.is_empty() {
            return Err(AgentsConfigError::Invalid(format!(
                "agent `{}`: program, home, profiles, warm_spare, container and remote are for protocol `hermes`",
                entry.id
            )));
        }
        let name = entry.name.unwrap_or_default();
        let command = entry.command.unwrap_or_default();
        if name.trim().is_empty() {
            return Err(AgentsConfigError::Invalid(format!("agent `{}`: name is empty", entry.id)));
        }
        if command.trim().is_empty() {
            return Err(AgentsConfigError::Invalid(format!("agent `{}`: command is empty", entry.id)));
        }
        specs.push(AgentSpec {
            id: entry.id,
            name,
            command,
            args: entry.args,
            env: entry.env.into_iter().collect(),
            description: entry.description,
        });
    }
    Ok(Parsed { acp: specs, hermes, prime: primes })
}

/// Ids are ASCII letters, digits, `-` and `_`, 1 to 64 characters.
fn validate_id(id: &str) -> Result<(), AgentsConfigError> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid { Ok(()) } else { Err(AgentsConfigError::Invalid(format!("invalid agent id `{id}`"))) }
}

/// Reads the agents file at `path`. A missing file means "not configured" and yields `None`, so the caller falls back
/// to the built-in entries.
///
/// # Errors
///
/// Fails if the file exists but cannot be read, or if its contents are invalid.
pub fn load_agents(path: &Path) -> Result<Option<Vec<AgentSpec>>, AgentsConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_agents(&text).map(Some),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(AgentsConfigError::Read { path: path.to_path_buf(), source }),
    }
}

/// The agent entries the server uses: the agents file when it exists, otherwise the built-in entries.
///
/// # Errors
///
/// Fails when the agents file exists but is unreadable or invalid.
pub fn configured_specs(path: &Path, fake_agent: Option<&Path>) -> Result<Vec<AgentSpec>, AgentsConfigError> {
    match load_agents(path)? {
        Some(specs) => Ok(specs),
        None => Ok(builtin_specs(fake_agent)),
    }
}

fn builtin(id: &str, name: &str, command: &str, args: &[&str], description: &str) -> AgentSpec {
    AgentSpec {
        id: id.to_owned(),
        name: name.to_owned(),
        command: command.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        env: Vec::new(),
        description: Some(description.to_owned()),
    }
}

/// The built-in entries. The demo agent is included only when `fake_agent` is given; the others come from the ACP
/// registry as of 2026-11-30.
#[must_use]
pub fn builtin_specs(fake_agent: Option<&Path>) -> Vec<AgentSpec> {
    let mut specs = Vec::new();
    if let Some(path) = fake_agent {
        specs.push(builtin(
            "demo",
            "Demo agent",
            &path.to_string_lossy(),
            &[],
            "Scripted test agent; never calls a model.",
        ));
    }
    specs.extend([
        builtin(
            "claude-code",
            "Claude Agent",
            "npx",
            &["-y", "@agentclientprotocol/claude-agent-acp@0.113.0"],
            "Anthropic Claude Agent over ACP.",
        ),
        builtin(
            "codex",
            "Codex",
            "npx",
            &["-y", "@agentclientprotocol/codex-acp@2.12.1"],
            "OpenAI Codex over ACP.",
        ),
        builtin(
            "gemini",
            "Gemini CLI",
            "npx",
            &["-y", "@google/gemini-cli@0.71.1", "--acp"],
            "Google Gemini CLI in ACP mode.",
        ),
        builtin("opencode", "OpenCode", "opencode", &["acp"], "OpenCode in ACP mode."),
        builtin("pi", "Pi", "npx", &["-y", "pi-acp@0.0.35"], "Pi over ACP."),
        builtin("hermes", "Hermes Agent", "hermes", &["acp"], "Hermes Agent in ACP mode."),
        builtin(
            "prime-acp",
            "Prime Agent (ACP)",
            "prime-agent",
            &["--mode", "acp"],
            "Prime Agent in ACP mode.",
        ),
    ]);
    specs
}

/// The catalog form of an agents-file entry: a command entry (`source = file`) that runs `command` with `args`.
/// The catalog lists it read-only and starts it through its resolver like any other command entry.
#[must_use]
pub fn catalog_spec(spec: &AgentSpec) -> dirigent_types::AgentSpec {
    use dirigent_types::catalog::{AuthHints, Launch, Links, Quirks, Trust};
    dirigent_types::AgentSpec {
        id: AgentId::new(spec.id.clone()),
        name: spec.name.clone(),
        description: spec.description.clone().unwrap_or_default(),
        protocol: AgentProtocol::Acp,
        source: dirigent_types::AgentSource::File,
        registry_id: None,
        aliases: Vec::new(),
        links: Links { docs: String::new(), repository: None },
        license: None,
        trust: Trust::User,
        install: Vec::new(),
        system: None,
        launch: Launch {
            program: Some(spec.command.clone()),
            args: spec.args.clone(),
            env: spec.env.iter().cloned().collect(),
        },
        auth: AuthHints::default(),
        quirks: Quirks::default(),
        verified: None,
        todo: Vec::new(),
    }
}

/// Whether `program` can be started: a path given with a directory part must be an executable file; a bare name must
/// resolve to an executable file in one of the directories of `path_var`.
#[must_use]
pub fn preflight(program: &str, path_var: Option<&OsStr>) -> bool {
    if program.trim().is_empty() {
        return false;
    }
    let candidate = Path::new(program);
    if candidate.components().count() > 1 {
        return is_executable_file(candidate);
    }
    path_var
        .is_some_and(|paths| std::env::split_paths(paths).any(|dir| is_executable_file(&dir.join(program))))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Builds one ACP driver per entry. `available` is set by [`preflight`] against `path_var`; an unavailable agent is
/// still listed, and starting a session with it fails.
#[must_use]
pub fn build_drivers(specs: &[AgentSpec], path_var: Option<&OsStr>) -> Vec<Arc<dyn AgentDriver>> {
    specs
        .iter()
        .map(|spec| {
            let available = preflight(&spec.command, path_var);
            if !available {
                tracing::warn!(agent = %spec.id, command = %spec.command, "agent command not found; agent unavailable");
            }
            let info = AgentInfo {
                id: AgentId::new(spec.id.clone()),
                name: spec.name.clone(),
                protocol: AgentProtocol::Acp,
                available,
                description: spec.description.clone(),
                runtime: None,
            };
            let command = AgentCommand {
                program: spec.command.clone(),
                args: spec.args.clone(),
                env: spec.env.clone(),
                env_remove_prefixes: Vec::new(),
            };
            Arc::new(AcpDriver::new(AcpAgentConfig { info, command })) as Arc<dyn AgentDriver>
        })
        .collect()
}
