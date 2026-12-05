//! The `protocol = "hermes"` entries of the agents file: one entry is one Hermes installation, which becomes one
//! agent with a profile choice per session.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;

use dirigent_drivers::AgentDriver;
use dirigent_drivers::hermes::{
    HermesDriver, HermesInstance, HermesInstanceConfig, ProfileFilter, SshTarget, Transport,
};
use serde::Deserialize;

use super::{AgentsConfigError, preflight};

/// The Hermes-only keys of an agent entry.
#[derive(Debug, Default)]
pub(super) struct RawHermes {
    pub(super) program: Option<String>,
    pub(super) home: Option<PathBuf>,
    pub(super) profiles: Option<RawProfiles>,
    pub(super) warm_spare: Option<bool>,
    pub(super) container: Option<String>,
    pub(super) remote: Option<RawRemote>,
}

impl RawHermes {
    /// Whether any Hermes-only key is set.
    pub(super) fn is_empty(&self) -> bool {
        self.program.is_none()
            && self.home.is_none()
            && self.profiles.is_none()
            && self.warm_spare.is_none()
            && self.container.is_none()
            && self.remote.is_none()
    }
}

/// `profiles = "all"` or `profiles = ["default", "coder"]`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RawProfiles {
    Word(String),
    List(Vec<String>),
}

/// The `[agent.remote]` table: a Hermes reached over SSH.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawRemote {
    ssh: String,
    program: Option<String>,
    known_hosts: PathBuf,
    control_dir: PathBuf,
}

/// One validated Hermes entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HermesSpec {
    /// The agent id.
    pub id: String,
    /// The Hermes installation the agent drives.
    pub config: HermesInstanceConfig,
    /// Optional one-line description.
    pub description: Option<String>,
}

/// Validates the Hermes keys of entry `id`.
pub(super) fn validate(
    id: &str,
    description: Option<String>,
    command: Option<String>,
    raw: RawHermes,
) -> Result<HermesSpec, AgentsConfigError> {
    let bad = |what: &str| AgentsConfigError::Invalid(format!("agent `{id}`: {what}"));
    let program = raw.program.or(command).unwrap_or_else(|| "hermes".to_owned());
    if program.trim().is_empty() {
        return Err(bad("program is empty"));
    }
    let profiles = match raw.profiles {
        None => ProfileFilter::All,
        Some(RawProfiles::Word(word)) if word == "all" => ProfileFilter::All,
        Some(RawProfiles::Word(word)) => {
            return Err(bad(&format!("profiles must be \"all\" or a list of names, not `{word}`")));
        }
        Some(RawProfiles::List(names)) => ProfileFilter::Only(names),
    };
    let transport = match (raw.remote, raw.container) {
        (Some(_), Some(_)) => return Err(bad("`remote` and `container` cannot be combined")),
        (Some(remote), None) => {
            let target = SshTarget {
                destination: remote.ssh,
                program: remote.program.unwrap_or_else(|| program.clone()),
                known_hosts: remote.known_hosts,
                control_dir: remote.control_dir,
            };
            target.check_control_path().map_err(|error| bad(&error.to_string()))?;
            Transport::Ssh(target)
        }
        (None, Some(container)) => Transport::Docker { container },
        (None, None) => Transport::Local,
    };
    let config = HermesInstanceConfig {
        id: id.to_owned(),
        program,
        home: raw.home,
        profiles,
        transport,
        warm_spare: raw.warm_spare.unwrap_or(false),
    };
    Ok(HermesSpec { id: id.to_owned(), config, description })
}

/// Builds one Hermes driver per entry. A local Hermes is available when its program passes [`preflight`]; one behind
/// SSH or in a container cannot be checked without running it, so it is listed as available.
#[must_use]
pub fn build_hermes_drivers(specs: &[HermesSpec], path_var: Option<&OsStr>) -> Vec<Arc<dyn AgentDriver>> {
    specs
        .iter()
        .map(|spec| {
            let available = spec.config.transport != Transport::Local || preflight(&spec.config.program, path_var);
            if !available {
                tracing::warn!(agent = %spec.id, program = %spec.config.program, "hermes not found; agent unavailable");
            }
            let instance = Arc::new(HermesInstance::new(spec.config.clone()));
            Arc::new(HermesDriver::new(instance, available)) as Arc<dyn AgentDriver>
        })
        .collect()
}
