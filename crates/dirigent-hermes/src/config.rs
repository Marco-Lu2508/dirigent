//! Configuration of one Hermes installation as Dirigent sees it.

use std::path::PathBuf;

/// One configured Hermes installation (an `[[agents]]` entry with `protocol = "hermes"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HermesInstanceConfig {
    /// Configured agent id; profile agents are named after it.
    pub id: String,
    /// Hermes executable: a name looked up on `PATH` or an absolute path.
    pub program: String,
    /// Hermes home root (`HERMES_HOME`); `None` leaves Hermes' own default in place.
    pub home: Option<PathBuf>,
    /// Which profiles of the home become agents.
    pub profiles: ProfileFilter,
    /// Where the Hermes commands run.
    pub transport: Transport,
    /// Keep one initialised viewer per profile ready for the next session.
    pub warm_spare: bool,
}

/// Selection of profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileFilter {
    /// Every profile found on the instance.
    All,
    /// Only the profiles with these names.
    Only(Vec<String>),
}

impl ProfileFilter {
    /// Whether a profile with this name is selected.
    #[must_use]
    pub fn allows(&self, name: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(names) => names.iter().any(|candidate| candidate == name),
        }
    }
}

/// Where the Hermes commands of an instance run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    /// On this machine, as the Dirigent user.
    Local,
    /// Over SSH with system OpenSSH.
    Ssh(SshTarget),
    /// Inside a running container, through `docker exec -i`.
    Docker {
        /// Container name or id.
        container: String,
    },
}

/// SSH settings of a remote instance. Keys stay in the user's SSH agent or key files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    /// SSH destination, for example `user@host`.
    pub destination: String,
    /// Hermes executable on the remote host.
    pub program: String,
    /// Dirigent-managed `known_hosts` file used for strict host key checking.
    pub known_hosts: PathBuf,
    /// Directory that holds the `ControlMaster` sockets (`%C` names).
    pub control_dir: PathBuf,
}
