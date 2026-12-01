//! Level 0: checks that read files, `PATH` and the runtimes. The first failure ends the checks, so one failing check
//! names one cause. A system install on the search path is the one case that starts a process: the resolver reads
//! its `--version`.

use std::ffi::OsStr;
use std::path::Path;

use dirigent_types::catalog::{
    AgentSpec, AgentState, Availability, CheckItem, Fix, InstallMethod, InstallSpec, LaunchOrigin,
};

use super::{MIN_FREE_BYTES, Preflight, fail, pass};
use crate::resolve::{ResolveError, ResolvedLaunch};
use crate::runtime::RuntimeId;

/// Programs whose presence explains a missing adapter: (entry id, program, explanation).
const ADAPTER_HINTS: &[(&str, &str, &str)] = &[(
    "claude-code",
    "claude",
    "the `claude` CLI is on PATH, but Dirigent needs the ACP adapter `claude-agent-acp`, which is a different program",
)];

/// What level 0 found: the verdict, the checks run so far, and the launch when one resolved.
pub(super) struct Local {
    pub(super) availability: Availability,
    pub(super) origin: Option<LaunchOrigin>,
    pub(super) installed_version: Option<String>,
    pub(super) checks: Vec<CheckItem>,
    pub(super) launch: Option<ResolvedLaunch>,
}

impl Local {
    fn new() -> Self {
        Self {
            availability: Availability::Ready,
            origin: None,
            installed_version: None,
            checks: Vec::new(),
            launch: None,
        }
    }

    /// Ends the checks with one failure: the verdict is `availability` and no later check runs.
    fn stop(mut self, availability: Availability, check: CheckItem) -> Self {
        self.availability = availability;
        self.checks.push(check);
        self
    }
}

impl Preflight {
    /// Runs the level-0 checks in order: platform, installed, runtime, executable, native, disk.
    pub(super) async fn local(&self, spec: &AgentSpec, state: &AgentState) -> Local {
        let mut out = Local::new();
        let platform = self.installer.platform.as_str();
        if !runnable_here(spec, platform) {
            let message = format!("{} has no build for {platform}", spec.name);
            return out.stop(Availability::Unsupported, fail("platform", message, None));
        }
        out.checks.push(pass("platform", format!("{platform} is supported")));
        let path = self.path();

        let record = self.installer.installed(&spec.id);
        let launch = match self.resolver.resolve(spec, state, record.as_ref(), self.secrets.as_ref()) {
            Ok(launch) => launch,
            Err(ResolveError::NoProgram(_)) => {
                let message = format!("{} is a command entry without a program", spec.name);
                return out.stop(Availability::Broken, fail("installed", message, None));
            }
            Err(ResolveError::NotInstalled(_)) => {
                return out.stop(Availability::NeedsInstall, not_installed(spec, &path));
            }
        };
        out.origin = Some(launch.origin);
        out.installed_version = launch.version.clone();
        let found = match launch.origin {
            LaunchOrigin::Managed => {
                format!("installed {}", launch.version.as_deref().unwrap_or("(version unknown)"))
            }
            LaunchOrigin::System => "a system install is on PATH".to_owned(),
            LaunchOrigin::Command => "a command entry".to_owned(),
        };
        out.checks.push(pass("installed", found));

        if let (LaunchOrigin::Managed, Some(record)) = (launch.origin, record.as_ref())
            && let Some(check) = self.runtime_check(spec, record.method).await
        {
            return out.stop(Availability::NeedsRuntime, check);
        }

        if !executable(&launch.command.program, &path) {
            let fix = (launch.origin != LaunchOrigin::Command).then_some(Fix::Install);
            let message = format!("{} is not an executable file", launch.command.program);
            return out.stop(Availability::Broken, fail("exec", message, fix));
        }

        if let Some(req) = &spec.quirks.requires_native
            && !on_path(&req.cmd, &path)
        {
            let fix = Fix::OpenUrl { url: req.url.clone() };
            return out.stop(
                Availability::NeedsInstall,
                fail("native", format!("{} is not installed", req.label), Some(fix)),
            );
        }

        if let Some(disk) = &self.disk {
            let dir = self.installer.layout().agents_dir();
            match disk(dir.as_path()) {
                Some(free) if free < MIN_FREE_BYTES => {
                    let message =
                        format!("{} MiB free, at least {} MiB needed", free >> 20, MIN_FREE_BYTES >> 20);
                    return out.stop(Availability::Broken, fail("disk", message, None));
                }
                Some(_) => out.checks.push(pass("disk", "enough free space")),
                None => {}
            }
        }
        out.launch = Some(launch);
        out
    }

    /// The runtime an installed npm or uv agent needs, when it is missing or outside the entry's range.
    async fn runtime_check(&self, spec: &AgentSpec, method: InstallMethod) -> Option<CheckItem> {
        match method {
            InstallMethod::Npm => {
                let range = spec
                    .install
                    .iter()
                    .find_map(|m| match m {
                        InstallSpec::Npm(npm) => Some(npm.node.clone()),
                        _ => None,
                    })
                    .flatten();
                self.need_runtime(RuntimeId::Node, range.as_deref(), "Node.js").await
            }
            InstallMethod::Uv => self.need_runtime(RuntimeId::Uv, None, "uv").await,
            _ => None,
        }
    }

    async fn need_runtime(&self, id: RuntimeId, range: Option<&str>, label: &str) -> Option<CheckItem> {
        if self.runtimes.find(id, range).await.is_some() {
            return None;
        }
        let name = match id {
            RuntimeId::Node => "node",
            RuntimeId::Uv => "uv",
        };
        let message = match (range, self.runtimes.find(id, None).await) {
            (Some(r), Some(found)) => format!("{label} {r} is required, but {} is installed", found.version),
            (Some(r), None) => format!("{label} {r} is required and not installed"),
            (None, _) => format!("{label} is required and not installed"),
        };
        Some(fail("runtime", message, Some(Fix::InstallRuntime { runtime: name.to_owned() })))
    }
}

/// True when the entry has a managed install for this platform, a system install, or no managed install at all.
fn runnable_here(spec: &AgentSpec, platform: &str) -> bool {
    spec.install.is_empty()
        || spec.system.is_some()
        || spec.install.iter().any(|m| match m {
            InstallSpec::Binary(b) => b.targets.contains_key(platform),
            _ => true,
        })
}

/// The "not installed" failure, naming the adapter that is on PATH instead when the entry has a known one.
fn not_installed(spec: &AgentSpec, path: &OsStr) -> CheckItem {
    let hint = ADAPTER_HINTS
        .iter()
        .find(|(id, program, _)| *id == spec.id.as_str() && on_path(program, path))
        .map_or_else(String::new, |(_, _, text)| format!(": {text}"));
    fail("installed", format!("{} is not installed{hint}", spec.name), Some(Fix::Install))
}

/// True when `program` names an executable somewhere on `path`.
fn on_path(program: &str, path: &OsStr) -> bool {
    std::env::split_paths(path).any(|dir| is_executable(&dir.join(program)))
}

/// A path with a directory part is checked as given; a bare name is searched on `path`.
fn executable(program: &str, path: &OsStr) -> bool {
    if Path::new(program).components().count() > 1 {
        is_executable(Path::new(program))
    } else {
        on_path(program, path)
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}
