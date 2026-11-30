//! Builds the argv that runs a Hermes command on the instance's transport: locally, over SSH or in a container.

use std::process::Stdio;

use dirigent_acp::AgentCommand;

use crate::config::{HermesInstanceConfig, SshTarget, Transport};
use crate::error::HermesError;

/// Inherited variables with this prefix never reach a Hermes process started by Dirigent.
pub(crate) const HERMES_ENV_PREFIX: &str = "HERMES_";

/// Builds the command that runs `hermes <args>` on the instance's transport.
///
/// `HERMES_HOME` is set for the Hermes process only when the instance configures a home. Over SSH and in a container
/// it is passed as a remote `env` assignment or `docker exec -e`, because the variable must reach the remote process.
#[must_use]
pub fn hermes_command(cfg: &HermesInstanceConfig, args: &[String]) -> AgentCommand {
    let home = cfg.home.as_ref().map(|path| path.display().to_string());
    match &cfg.transport {
        Transport::Local => AgentCommand {
            program: cfg.program.clone(),
            args: args.to_vec(),
            env: home.map_or_else(Vec::new, |root| vec![("HERMES_HOME".to_owned(), root)]),
            env_remove_prefixes: vec![HERMES_ENV_PREFIX.to_owned()],
        },
        Transport::Docker { container } => {
            let mut words = vec!["exec".to_owned(), "-i".to_owned()];
            if let Some(root) = home {
                words.push("-e".to_owned());
                words.push(format!("HERMES_HOME={root}"));
            }
            words.push(container.clone());
            words.push(cfg.program.clone());
            words.extend(args.iter().cloned());
            AgentCommand {
                program: "docker".to_owned(),
                args: words,
                env: Vec::new(),
                env_remove_prefixes: vec![HERMES_ENV_PREFIX.to_owned()],
            }
        }
        Transport::Ssh(target) => {
            let mut remote = Vec::new();
            if let Some(root) = home {
                remote.push("env".to_owned());
                remote.push(format!("HERMES_HOME={root}"));
            }
            remote.push(target.program.clone());
            remote.extend(args.iter().cloned());
            let remote_line = remote.iter().map(|word| shell_quote(word)).collect::<Vec<_>>().join(" ");
            let mut words = ssh_options(target);
            // `--` ends option parsing before the destination, so a destination can never be read as an option.
            words.push("--".to_owned());
            words.push(target.destination.clone());
            words.push(remote_line);
            AgentCommand {
                program: "ssh".to_owned(),
                args: words,
                env: Vec::new(),
                env_remove_prefixes: vec![HERMES_ENV_PREFIX.to_owned()],
            }
        }
    }
}

/// OpenSSH options for every SSH call of an instance: keys only, strict host keys, one shared `ControlMaster`.
#[must_use]
pub fn ssh_options(target: &SshTarget) -> Vec<String> {
    vec![
        "-T".to_owned(),
        "-o".to_owned(),
        "BatchMode=yes".to_owned(),
        "-o".to_owned(),
        "StrictHostKeyChecking=yes".to_owned(),
        "-o".to_owned(),
        format!("UserKnownHostsFile={}", target.known_hosts.display()),
        "-o".to_owned(),
        "ControlMaster=auto".to_owned(),
        "-o".to_owned(),
        format!("ControlPath={}/%C", target.control_dir.display()),
        "-o".to_owned(),
        "ControlPersist=60".to_owned(),
    ]
}

/// Quotes one word for a POSIX shell. Words made only of safe characters are returned unchanged.
pub(crate) fn shell_quote(word: &str) -> String {
    let safe =
        !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "_./:=@%+,-".contains(c));
    if safe {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Converts a command description into a tokio process with the `HERMES_*` variables removed.
pub(crate) fn to_tokio(command: &AgentCommand) -> tokio::process::Command {
    let mut process = tokio::process::Command::new(&command.program);
    for (key, _) in std::env::vars_os() {
        let Some(name) = key.to_str() else { continue };
        if command.env_remove_prefixes.iter().any(|prefix| name.starts_with(prefix.as_str())) {
            process.env_remove(&key);
        }
    }
    process.args(&command.args).envs(command.env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null());
    process
}

/// Spawns `process`, retrying briefly on `ETXTBSY`. An executable that is still open for writing somewhere cannot be
/// executed: an upgrade that is replacing the `hermes` script, or (in tests) another thread that forks while a script
/// is being written, because the forked child holds the write descriptor until its own `exec`.
pub(crate) async fn spawn_retrying(
    process: &mut tokio::process::Command,
) -> std::io::Result<tokio::process::Child> {
    const ETXTBSY: i32 = 26;
    const ATTEMPTS: u32 = 6;
    let mut attempt = 0;
    loop {
        match process.spawn() {
            Err(error) if cfg!(unix) && error.raw_os_error() == Some(ETXTBSY) && attempt + 1 < ATTEMPTS => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(10 << attempt)).await;
            }
            other => return other,
        }
    }
}

/// Maps a spawn failure: a missing executable is `NotInstalled`, anything else is an I/O error.
pub(crate) fn spawn_error(error: std::io::Error) -> HermesError {
    if error.kind() == std::io::ErrorKind::NotFound {
        HermesError::NotInstalled
    } else {
        HermesError::Io(error)
    }
}
