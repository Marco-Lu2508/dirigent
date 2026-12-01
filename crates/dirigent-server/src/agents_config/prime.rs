//! The `protocol = "prime"` entries of the agents file: one entry is one Prime daemon, and every session of the entry
//! runs in that daemon. The `prime.*` keys follow P1-prime.md section (d).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_drivers::AgentDriver;
use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_prime::{Endpoint, SpawnPolicy};
use dirigent_types::{AgentId, AgentInfo, AgentProtocol};
use serde::Deserialize;

use super::{AgentsConfigError, preflight};

/// Program of a Prime entry when `command` is not set.
const DEFAULT_COMMAND: &str = "prime-agent";
/// Name of a Prime entry when `name` is not set.
const DEFAULT_NAME: &str = "Prime Agent";

/// The `prime.*` table of an agent entry.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawPrime {
    socket: Option<PathBuf>,
    agent_dir: Option<PathBuf>,
    spawn: Option<String>,
    telemetry: Option<String>,
}

/// One validated Prime entry, before it becomes a driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimeSpec {
    /// Stable identifier, unique within the file.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Optional one-line description.
    pub description: Option<String>,
    /// Program that starts the daemon when it is absent.
    pub command: String,
    /// Socket of the daemon. `None` means `<data_dir>/prime/daemon.sock`.
    pub socket: Option<PathBuf>,
    /// Agent directory of a daemon started by Dirigent.
    pub agent_dir: Option<PathBuf>,
    /// Whether a missing daemon is started.
    pub spawn: SpawnPolicy,
    /// Whether the workers are asked not to send telemetry.
    pub telemetry_off: bool,
    /// Environment of the daemon and of every worker.
    pub env: Vec<(String, String)>,
}

/// Validates one `protocol = "prime"` entry.
///
/// # Errors
///
/// Fails on an empty `name` or `command`, on `prime.spawn` other than `if_absent` or `never`, and on
/// `prime.telemetry` other than `inherit` or `off`.
pub(super) fn validate(
    id: &str,
    name: Option<String>,
    description: Option<String>,
    command: Option<String>,
    env: Vec<(String, String)>,
    raw: RawPrime,
) -> Result<PrimeSpec, AgentsConfigError> {
    let invalid = |msg: String| AgentsConfigError::Invalid(format!("agent `{id}`: {msg}"));
    let spawn = match raw.spawn.as_deref().unwrap_or("if_absent") {
        "if_absent" => SpawnPolicy::IfAbsent,
        "never" => SpawnPolicy::Never,
        other => return Err(invalid(format!("prime.spawn must be `if_absent` or `never`, not `{other}`"))),
    };
    let telemetry_off = match raw.telemetry.as_deref().unwrap_or("inherit") {
        "inherit" => false,
        "off" => true,
        other => return Err(invalid(format!("prime.telemetry must be `inherit` or `off`, not `{other}`"))),
    };
    let name = name.unwrap_or_else(|| DEFAULT_NAME.to_owned());
    if name.trim().is_empty() {
        return Err(invalid("name is empty".to_owned()));
    }
    let command = command.unwrap_or_else(|| DEFAULT_COMMAND.to_owned());
    if command.trim().is_empty() {
        return Err(invalid("command is empty".to_owned()));
    }
    Ok(PrimeSpec {
        id: id.to_owned(),
        name,
        description,
        command,
        socket: raw.socket,
        agent_dir: raw.agent_dir,
        spawn,
        telemetry_off,
        env,
    })
}

/// Builds one Prime driver per entry. A daemon that Dirigent may start is listed as available; a `spawn = "never"`
/// entry is listed as available too, because its daemon is checked when a session starts.
#[must_use]
pub fn build_prime_drivers(
    specs: &[PrimeSpec],
    data_dir: &Path,
    path_var: Option<&OsStr>,
) -> Vec<Arc<dyn AgentDriver>> {
    specs
        .iter()
        .map(|spec| {
            let available = spec.spawn == SpawnPolicy::Never || preflight(&spec.command, path_var);
            if !available {
                tracing::warn!(agent = %spec.id, command = %spec.command, "prime command not found; agent unavailable");
            }
            let info = AgentInfo {
                id: AgentId::new(spec.id.clone()),
                name: spec.name.clone(),
                protocol: AgentProtocol::Prime,
                available,
                description: spec.description.clone(),
                runtime: None,
            };
            let endpoint = Endpoint {
                socket: spec.socket.clone().unwrap_or_else(|| data_dir.join("prime").join("daemon.sock")),
                binary: PathBuf::from(&spec.command),
                agent_dir: spec.agent_dir.clone(),
                spawn: spec.spawn,
                env: spec.env.clone(),
                log_file: Some(data_dir.join("logs").join("prime-daemon.log")),
            };
            let mut config = PrimeAgentConfig::new(info, endpoint);
            config.telemetry_off = spec.telemetry_off;
            Arc::new(PrimeDriver::new(config)) as Arc<dyn AgentDriver>
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents_config::{parse_agents, parse_hermes_agents, parse_prime_agents};

    #[test]
    fn prime_entry_defaults_to_prime_agent_and_if_absent() {
        let specs = parse_prime_agents("[[agent]]\nid = \"p\"\nprotocol = \"prime\"\n").expect("parse");
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].command, "prime-agent");
        assert_eq!(specs[0].name, "Prime Agent");
        assert_eq!(specs[0].spawn, SpawnPolicy::IfAbsent);
        assert!(!specs[0].telemetry_off);
        assert!(specs[0].socket.is_none());
    }

    #[test]
    fn prime_table_sets_socket_spawn_and_telemetry() {
        let text = "[[agent]]\nid = \"p\"\nprotocol = \"prime\"\nenv = { FOO = \"bar\" }\n\
                    [agent.prime]\nsocket = \"/tmp/x.sock\"\nagent_dir = \"/tmp/agents\"\n\
                    spawn = \"never\"\ntelemetry = \"off\"\n";
        let specs = parse_prime_agents(text).expect("parse");
        assert_eq!(specs[0].socket.as_deref(), Some(Path::new("/tmp/x.sock")));
        assert_eq!(specs[0].agent_dir.as_deref(), Some(Path::new("/tmp/agents")));
        assert_eq!(specs[0].spawn, SpawnPolicy::Never);
        assert!(specs[0].telemetry_off);
        assert_eq!(specs[0].env, vec![("FOO".to_owned(), "bar".to_owned())]);
    }

    #[test]
    fn invalid_spawn_and_telemetry_values_are_refused() {
        let bad_spawn = "[[agent]]\nid = \"p\"\nprotocol = \"prime\"\n[agent.prime]\nspawn = \"always\"\n";
        assert!(parse_prime_agents(bad_spawn).is_err());
        let bad_telemetry =
            "[[agent]]\nid = \"p\"\nprotocol = \"prime\"\n[agent.prime]\ntelemetry = \"yes\"\n";
        assert!(parse_prime_agents(bad_telemetry).is_err());
    }

    #[test]
    fn prime_keys_on_other_protocols_are_refused() {
        let on_acp = "[[agent]]\nid = \"a\"\nprotocol = \"acp\"\nname = \"A\"\ncommand = \"a\"\n[agent.prime]\nspawn = \"never\"\n";
        assert!(parse_agents(on_acp).is_err());
        let on_hermes = "[[agent]]\nid = \"h\"\nprotocol = \"hermes\"\n[agent.prime]\nspawn = \"never\"\n";
        assert!(parse_hermes_agents(on_hermes).is_err());
    }

    #[test]
    fn prime_entries_are_not_acp_entries() {
        let text = "[[agent]]\nid = \"p\"\nprotocol = \"prime\"\n";
        let agents = parse_agents(text).expect("acp list");
        assert!(agents.is_empty(), "{} Prime entries", agents.len());
    }
}
