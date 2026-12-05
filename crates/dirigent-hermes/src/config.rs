//! Configuration of one Hermes installation as Dirigent sees it.

use std::path::PathBuf;

use crate::error::HermesError;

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

/// Bytes `ssh` appends to the configured directory: `/`, the 40-character `%C` hash and the `.` plus 16 random
/// characters of the temporary name it binds before renaming the socket.
const CONTROL_PATH_SUFFIX_LEN: usize = 1 + 40 + 1 + 16;

/// The longest Unix socket path, terminating NUL included (`sun_path`): 108 on Linux, 104 on the BSDs and macOS.
const SUN_PATH_LEN: usize = if cfg!(target_os = "linux") { 108 } else { 104 };

impl SshTarget {
    /// The length in bytes of the longest `ControlPath` socket name `ssh` will bind in [`Self::control_dir`].
    #[must_use]
    pub fn control_path_len(&self) -> usize {
        self.control_dir.as_os_str().len() + CONTROL_PATH_SUFFIX_LEN
    }

    /// Checks that the `ControlMaster` socket path fits into a Unix socket address. `ssh` would otherwise exit 255
    /// with `unix_listener: path ... too long for Unix domain socket` on every call.
    ///
    /// # Errors
    ///
    /// [`HermesError::Ssh`] naming the length, the limit and the advice to use a shorter directory.
    pub fn check_control_path(&self) -> Result<(), HermesError> {
        let len = self.control_path_len();
        if len < SUN_PATH_LEN {
            return Ok(());
        }
        let longest_dir = SUN_PATH_LEN - 1 - CONTROL_PATH_SUFFIX_LEN;
        Err(HermesError::Ssh(format!(
            "control_dir `{}` is too long: the ControlMaster socket path would take {len} bytes, but a Unix socket \
             path holds at most {} bytes; use a directory of at most {longest_dir} bytes (for example under /tmp \
             or /var/lib/dirigent)",
            self.control_dir.display(),
            SUN_PATH_LEN - 1,
        )))
    }
}
