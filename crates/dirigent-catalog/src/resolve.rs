//! Turns a catalog entry, the user's overrides and an install record into the command that starts the agent.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use dirigent_acp::AgentCommand;
use dirigent_types::catalog::SourcePreference;
use dirigent_types::catalog::{AgentSpec, AgentState, InstallMethod, InstallSpec, LaunchOrigin, PathMap};
use dirigent_types::ids::AgentId;
use thiserror::Error;

use crate::install::InstalledRecord;

/// Supplies secret environment values by name. The server reads them from its own environment.
pub trait SecretResolver: Send + Sync {
    /// The value of the secret `name` of `agent`, if one is set.
    fn get(&self, agent: &AgentId, name: &str) -> Option<String>;
}

/// A resolver that knows no secrets.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSecrets;

impl SecretResolver for NoSecrets {
    fn get(&self, _agent: &AgentId, _name: &str) -> Option<String> {
        None
    }
}

/// Why no launch command could be built.
#[derive(Debug, Error)]
pub enum ResolveError {
    /// There is no managed install and no usable system install, or the preference excludes the one that exists.
    #[error("{0} is not installed")]
    NotInstalled(AgentId),
    /// A command entry names no program.
    #[error("{0} has no program to run")]
    NoProgram(AgentId),
}

/// The command to start an agent and what to tell the session about it.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedLaunch {
    /// The process to start. Its `env` holds secret values: never log it.
    pub command: AgentCommand,
    /// Where the program comes from.
    pub origin: LaunchOrigin,
    /// The installed version, or what `--version` printed for a system install.
    pub version: Option<String>,
    /// False when the agent must not be offered file-system access through the client.
    pub client_fs: bool,
    /// Rewrite of the session's working directory, for wrappers.
    pub path_map: Option<PathMap>,
}

impl fmt::Debug for ResolvedLaunch {
    /// Prints environment variable names only: values may be secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.command.env.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("ResolvedLaunch")
            .field("program", &self.command.program)
            .field("args", &self.command.args)
            .field("env", &names)
            .field("origin", &self.origin)
            .field("version", &self.version)
            .field("client_fs", &self.client_fs)
            .field("path_map", &self.path_map)
            .finish()
    }
}

/// Builds [`ResolvedLaunch`]es. It runs `--version` of a system install, so call it from a blocking context.
///
/// The launch environment is an allowlist: the minimal base ([`crate::agent_env`]), the entry's and the
/// user's own variables, the entry's `auth.env` names (values from the secret resolver, else the plain
/// process environment) and the stored secret names. Nothing else of the server's environment reaches the
/// agent; [`crate::agent_env::remove_prefixes`] also strips it from what the spawn would inherit.
#[derive(Debug, Clone, Default)]
pub struct Resolver {
    search_path: Option<OsString>,
    home: Option<PathBuf>,
    /// A synthetic process environment for the minimal base and `auth.env` lookups. Tests use it so the
    /// test process's own environment is never mutated; production reads the real one.
    base_env: Option<BTreeMap<String, String>>,
}

impl Resolver {
    /// A resolver that searches the process's `PATH` and expands `~` with `HOME`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Searches this `PATH` for system programs and hands it on to launches, instead of the process's.
    #[must_use]
    pub fn with_search_path(mut self, path: OsString) -> Self {
        self.search_path = Some(path);
        self
    }

    /// Expands `~` in `probe_dirs` with this directory instead of `HOME`.
    #[must_use]
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// Reads the minimal base and the plain `auth.env` values from `env` instead of the process's. Tests use
    /// it with marker secrets; production never calls it.
    #[must_use]
    pub fn with_base_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.base_env = Some(env);
        self
    }

    /// One variable of the (possibly synthetic) process environment.
    fn lookup(&self, name: &str) -> Option<String> {
        match &self.base_env {
            Some(env) => env.get(name).cloned(),
            None => std::env::var(name).ok(),
        }
    }

    /// The names the process environment holds: the synthetic one's keys, else the real one's.
    fn inherited_keys(&self) -> Vec<String> {
        match &self.base_env {
            Some(env) => env.keys().cloned().collect(),
            None => std::env::vars_os().map(|(key, _)| key.to_string_lossy().into_owned()).collect(),
        }
    }

    /// The prefixes that keep an agent's spawn at exactly the allowlist in `env`.
    fn remove_prefixes(&self, env: &BTreeMap<String, String>) -> Vec<String> {
        let keep: BTreeSet<String> = env.keys().cloned().collect();
        crate::agent_env::remove_prefixes(&keep, self.inherited_keys())
    }

    /// Chooses managed, system or command launch and builds the command.
    ///
    /// Environment layers merge as minimal base < entry < user overrides < `auth.env` secrets < stored
    /// secret names; `{install_dir}` expands in the entry and override layers when there is an install.
    ///
    /// # Errors
    ///
    /// Returns [`ResolveError::NotInstalled`] when nothing runnable is allowed by the preference, and
    /// [`ResolveError::NoProgram`] for a command entry without a program.
    pub fn resolve(
        &self,
        spec: &AgentSpec,
        state: &AgentState,
        installed: Option<&InstalledRecord>,
        secrets: &dyn SecretResolver,
    ) -> Result<ResolvedLaunch, ResolveError> {
        let pref = state.source_preference;
        if spec.install.is_empty() && spec.system.is_none() {
            return self.command_launch(spec, state, secrets);
        }
        if let (Some(record), true) = (installed, pref != SourcePreference::System) {
            return Ok(self.managed(spec, state, record, secrets));
        }
        if pref != SourcePreference::Managed
            && let Some((program, version)) = self.find_system(spec)
        {
            let args = spec.system.as_ref().and_then(|s| s.args.clone());
            let args = state.args.clone().or(args).unwrap_or_else(|| spec.launch.args.clone());
            let env = self.merged_env(spec, state, None, secrets);
            let remove = self.remove_prefixes(&env);
            let command =
                AgentCommand { program, args, env: env.into_iter().collect(), env_remove_prefixes: remove };
            return Ok(finish(spec, command, LaunchOrigin::System, version));
        }
        Err(ResolveError::NotInstalled(spec.id.clone()))
    }

    fn command_launch(
        &self,
        spec: &AgentSpec,
        state: &AgentState,
        secrets: &dyn SecretResolver,
    ) -> Result<ResolvedLaunch, ResolveError> {
        let program = spec.launch.program.clone().ok_or_else(|| ResolveError::NoProgram(spec.id.clone()))?;
        let args = state.args.clone().unwrap_or_else(|| spec.launch.args.clone());
        let env = self.merged_env(spec, state, None, secrets);
        let remove = self.remove_prefixes(&env);
        let command =
            AgentCommand { program, args, env: env.into_iter().collect(), env_remove_prefixes: remove };
        Ok(finish(spec, command, LaunchOrigin::Command, None))
    }

    fn managed(
        &self,
        spec: &AgentSpec,
        state: &AgentState,
        record: &InstalledRecord,
        secrets: &dyn SecretResolver,
    ) -> ResolvedLaunch {
        let args = state.args.clone().unwrap_or_else(|| method_args(spec, record));
        let mut env = self.merged_env(spec, state, Some(&record.dir), secrets);
        let mut dirs: Vec<PathBuf> = record.runtime.iter().map(|r| r.bin_dir.clone()).collect();
        match record.method {
            InstallMethod::Npm => dirs.push(record.dir.join("npm").join("node_modules").join(".bin")),
            InstallMethod::Uv => dirs.push(record.dir.join("uv").join("bin")),
            _ => {}
        }
        if !dirs.is_empty() {
            // Search path and inherited PATH both belong in the launch
            // PATH (search path first): replacing PATH outright would
            // strand the agent without system tools such as `sh`.
            if let Some(search) = &self.search_path {
                dirs.extend(std::env::split_paths(search));
            }
            if let Some(inherited) = self.lookup("PATH") {
                dirs.extend(std::env::split_paths(&inherited));
            }
            if let Ok(path) = std::env::join_paths(dirs) {
                env.insert("PATH".to_owned(), path.to_string_lossy().into_owned());
            }
        }
        let remove = self.remove_prefixes(&env);
        let program = record.program_path().to_string_lossy().into_owned();
        let command =
            AgentCommand { program, args, env: env.into_iter().collect(), env_remove_prefixes: remove };
        finish(spec, command, LaunchOrigin::Managed, Some(record.version.clone()))
    }

    /// The user-managed program: `cmd` on the search path, then in `probe_dirs`; with its `--version` line.
    fn find_system(&self, spec: &AgentSpec) -> Option<(String, Option<String>)> {
        let system = spec.system.as_ref()?;
        let cmd = system.cmd.clone().or_else(|| spec.launch.program.clone())?;
        let path = self.search_path.clone().or_else(|| std::env::var_os("PATH")).unwrap_or_default();
        let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        dirs.extend(system.probe_dirs.iter().map(|d| self.expand_tilde(d)));
        let program = dirs.iter().map(|d| d.join(&cmd)).find(|p| is_executable(p))?;
        let version = system_version(&program);
        Some((program.to_string_lossy().into_owned(), version))
    }

    fn expand_tilde(&self, dir: &str) -> PathBuf {
        let home = self.home.clone().or_else(|| self.lookup("HOME").map(PathBuf::from));
        match (dir.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(dir),
        }
    }

    /// Minimal base < entry < user overrides < `auth.env` secrets < stored secret names, blocked names
    /// scrubbed, `{install_dir}` expanded in the entry and override layers when there is an install.
    /// `auth.env` values come from the secret resolver first (store, `DIRIGENT_SECRET_*`), then plainly
    /// from the process environment — listing a name in `auth.env` is what allows it into the agent.
    fn merged_env(
        &self,
        spec: &AgentSpec,
        state: &AgentState,
        install_dir: Option<&Path>,
        secrets: &dyn SecretResolver,
    ) -> BTreeMap<String, String> {
        let expand = |value: &String| match install_dir {
            Some(dir) => value.replace("{install_dir}", &dir.to_string_lossy()),
            None => value.clone(),
        };
        let mut env = crate::agent_env::minimal_from(&|name| self.lookup(name));
        if let Some(path) = &self.search_path {
            // Prepend, never replace: the agent still needs the system
            // PATH (sh, git, …) next to the search directory.
            let merged = match self.lookup("PATH") {
                Some(inherited) if !inherited.is_empty() => {
                    format!("{}:{}", path.to_string_lossy(), inherited)
                }
                _ => path.to_string_lossy().into_owned(),
            };
            env.insert("PATH".to_owned(), merged);
        }
        env.extend(spec.launch.env.iter().map(|(k, v)| (k.clone(), expand(v))));
        env.extend(state.env.iter().map(|(k, v)| (k.clone(), expand(v))));
        for name in &spec.auth.env {
            if crate::agent_env::is_blocked(name) {
                continue;
            }
            if let Some(value) = secrets.get(&spec.id, name).or_else(|| self.lookup(name)) {
                env.insert(name.clone(), value);
            }
        }
        for name in &state.secret_names {
            if let Some(value) = secrets.get(&spec.id, name) {
                env.insert(name.clone(), value);
            }
        }
        crate::agent_env::scrub(&mut env);
        env
    }
}

/// The arguments of the method that made `record`: a binary target's own, else the entry's launch arguments.
fn method_args(spec: &AgentSpec, record: &InstalledRecord) -> Vec<String> {
    let own = spec.install.iter().find_map(|m| match m {
        InstallSpec::Binary(b) if record.method == InstallMethod::Binary => {
            b.targets.get(&record.platform).and_then(|t| t.args.clone())
        }
        _ => None,
    });
    own.unwrap_or_else(|| spec.launch.args.clone())
}

fn finish(
    spec: &AgentSpec,
    command: AgentCommand,
    origin: LaunchOrigin,
    version: Option<String>,
) -> ResolvedLaunch {
    ResolvedLaunch {
        command,
        origin,
        version,
        client_fs: spec.quirks.client_fs.unwrap_or(true),
        path_map: spec.quirks.path_map.clone(),
    }
}

/// The first line `<program> --version` prints, best effort within 5 s. The probe runs with a cleared
/// environment plus the minimal base only: a system binary must never read the server's secrets.
fn system_version(program: &Path) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut child = loop {
        match std::process::Command::new(program)
            .arg("--version")
            .env_clear()
            .envs(crate::agent_env::minimal_os())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            // A program written a moment ago can still be open for writing in a forked process.
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => break other.ok()?,
        }
    };
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut text);
        text
    });
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    let text = reader.join().ok()?;
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}
