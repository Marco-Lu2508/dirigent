//! The installer: one immutable install per version, built in staging, verified, then made active atomically.

mod manage;
mod methods;
mod record;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dirigent_acp::{AcpProbe, ProbeOptions};
use dirigent_types::catalog::{
    AgentSpec, AgentState, InstallMethod, InstallSpec, JobPhase, SourcePreference,
};
use dirigent_types::ids::AgentId;
use futures::future::BoxFuture;

pub(crate) use self::record::now_ms;
pub use self::record::{InstalledRecord, RuntimeUsed};
use self::record::{dir_size, read_record, sha256_hex, write_record};
use crate::fetch::Progress;
use crate::install_error::InstallError;
use crate::layout::{Active, AgentLock, DirGuard, Layout, is_plain, write_active};
use crate::npm::InstallEnv;
use crate::platform::PlatformKey;
use crate::resolve::{NoSecrets, ResolvedLaunch, Resolver};

/// Checks a freshly installed version before it becomes active. Passing one is optional only because the
/// installer always runs its built-in light probe first (executable, binary checksum, `--version` with an
/// ACP-handshake fallback); `None` means that probe alone, never "skip verification". A `Some` verifier
/// (in production, the ACP handshake) runs additionally, after the light probe passes.
pub trait Verifier: Send + Sync {
    /// `Ok` when the agent starts and answers; `Err` carries the reason shown to the user.
    fn verify(&self, launch: &ResolvedLaunch) -> BoxFuture<'_, Result<(), String>>;
}

/// Receives what an install is doing. Implementations must not block.
pub trait InstallEvents: Send + Sync {
    /// A new step began.
    fn phase(&self, phase: JobPhase);
    /// Bytes arrived or were produced.
    fn progress(&self, progress: Progress);
}

/// Ignores all events.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoEvents;

impl InstallEvents for NoEvents {
    fn phase(&self, _phase: JobPhase) {}
    fn progress(&self, _progress: Progress) {}
}

/// What the caller decided about one install.
#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    /// Force this method (`agent_state.method`); `None` takes the first runnable one.
    pub method: Option<InstallMethod>,
    /// The version to install; `None` takes the entry's pin. A version other than the pin needs
    /// `accept_unreviewed`, and success is reported only when that version was actually built.
    pub version: Option<String>,
    /// Install `version` although this server's catalog does not ship (review) it. Methods that carry no
    /// artifact for it (binary) fail honestly instead of installing the pin.
    pub accept_unreviewed: bool,
    /// Use only what is in the cache and the seed directories.
    pub offline: bool,
    /// The text the user echoed back for a script or an unchecked download. The agent id itself is also
    /// accepted and translated into the chosen method's text.
    pub confirm: Option<String>,
    /// Run an unpinned script, or use an unchecked download, without echoing the text.
    pub accept_unverified: bool,
}

/// Installs, activates and removes managed versions of agents below the data directory.
#[derive(Debug, Clone)]
pub struct Installer {
    pub(crate) layout: Layout,
    pub(crate) env: InstallEnv,
    pub(crate) platform: String,
    resolver: Arc<Resolver>,
    seed_dirs: Vec<PathBuf>,
}

impl Installer {
    /// An installer over `env.data_dir`. `seed_dirs` are the read-only directories offline installs may use; they
    /// must be the ones the downloader of `env.runtimes` reads.
    #[must_use]
    pub fn new(env: InstallEnv, resolver: Arc<Resolver>, seed_dirs: Vec<PathBuf>) -> Self {
        let platform = PlatformKey::host().map_or("unknown", |p| p.as_str()).to_owned();
        Self { layout: Layout::new(env.data_dir.clone()), env, platform, resolver, seed_dirs }
    }

    /// The layout this installer writes to.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// True when the cache or a seed directory holds a file named by this sha256.
    pub(crate) fn has_local(&self, sha256: &str) -> bool {
        let sha = sha256.to_ascii_lowercase();
        std::iter::once(self.layout.downloads_dir())
            .chain(self.seed_dirs.iter().cloned())
            .any(|d| d.join(&sha).is_file())
    }

    /// Installs the requested version (by default the entry's pin) and makes it active once it verifies.
    ///
    /// The version is built in a staging directory (uv builds in place, because its environments hold absolute
    /// paths), moved to `<version>/<platform>/`, verified, and only then written to `active.json`. A failed check
    /// removes the new version; the previous one stays active. A cancelled (dropped) install leaves no staging.
    ///
    /// Verification always runs: the built-in light probe (the program exists and is executable, a binary's
    /// recorded checksum matches its pin, `<program> --version` succeeds — with an ACP handshake as fallback
    /// for programs that answer `--version` poorly), then `verify` when the caller passes one. `None` never
    /// skips verification, so a production install without a verifier cannot activate a broken program.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError`]: [`Busy`](InstallError::Busy) when another operation holds the agent's lock,
    /// [`VerifyFailed`](InstallError::VerifyFailed) when a check refuses, [`UnreviewedVersion`],
    /// [`VersionUnavailable`] or [`VersionMismatch`] when the requested version is not the one built, and the
    /// method's own errors.
    pub async fn install(
        &self,
        spec: &AgentSpec,
        mut opts: InstallOptions,
        verify: Option<&dyn Verifier>,
        ev: &dyn InstallEvents,
    ) -> Result<InstalledRecord, InstallError> {
        let id = &spec.id;
        check_name(id.as_str())?;
        ev.phase(JobPhase::Resolve);
        let chosen = choose(spec, &self.platform, opts.method)?;
        let method = effective_method(chosen, &opts)?;
        // The agent-id alias: a client that echoed the id instead of the text confirms the method that
        // actually runs, so translate it before dispatch (the server gate accepts the same alias).
        if opts.confirm.as_deref() == Some(id.as_str())
            && let Some(text) = crate::confirm::required_text(&method, &self.platform)
        {
            opts.confirm = Some(text);
        }
        let _lock = AgentLock::acquire(&self.layout, id)?;
        let staging = self.layout.staging_dir(id);
        let mut work = DirGuard::new(staging.clone());
        std::fs::create_dir_all(&staging)?;
        let (dest, in_place) = match &*method {
            InstallSpec::Uv(uv) => (self.place(id, &crate::uv::pinned_version(&uv.version)), true),
            _ => (staging.clone(), false),
        };
        if in_place {
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            std::fs::create_dir_all(&dest)?;
            work = DirGuard::new(dest.clone());
        }
        let built = match &*method {
            InstallSpec::Binary(b) => methods::binary(self, b, &opts, &dest, ev).await?,
            InstallSpec::Npm(n) => methods::npm(self, n, &opts, &dest, ev).await?,
            InstallSpec::Uv(u) => methods::uv(self, u, &dest, ev).await?,
            InstallSpec::Script(s) => methods::script(self, id, s, &opts, &dest, ev).await?,
        };
        check_name(&built.version)?;
        // Success means the requested version: a build that produced another one is a failure, never a
        // quiet reinstall of the pin under the requested version's name.
        if let Some(expected) = expected_version(&method, &opts)
            && built.version != expected
        {
            return Err(InstallError::VersionMismatch { requested: expected, actual: built.version });
        }
        let target = self.place(id, &built.version);
        let digest = sha256_hex(serde_json::to_string(&*method).unwrap_or_default().as_bytes());
        if dest != target
            && let Some(existing) = read_record(&target)
            && existing.spec_digest == digest
            && existing.version == built.version
        {
            // The same build is already on disk: keep it, but verify it like a fresh install before
            // activating. A different digest falls through and replaces the old install with the new build.
            ev.phase(JobPhase::Check);
            self.verify_record(spec, &existing, &method, verify).await?;
            return self.finish_existing(id, existing);
        }
        let mut record = InstalledRecord {
            agent_id: id.clone(),
            version: built.version,
            platform: self.platform.clone(),
            method: method_of(&method),
            program: built.program,
            spec_digest: digest,
            runtime: built.runtime,
            sha256: built.sha256,
            integrity: built.integrity,
            lockfile_sha256: built.lockfile_sha256,
            checksum: built.checksum,
            size_bytes: dir_size(&dest),
            installed_at_ms: now_ms(),
            dir: target.clone(),
            active: false,
        };
        write_record(&dest, &record)?;
        if dest != target {
            if target.exists() {
                std::fs::remove_dir_all(&target)?;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&dest, &target)?;
        }
        work.disarm();
        let mut placed = DirGuard::new(target.clone()).prune_parent();
        // Verification is not optional: the light probe always runs, then the caller's verifier if any.
        // Only a record that passes becomes active; a failure drops `placed` and removes the new version.
        ev.phase(JobPhase::Check);
        self.verify_record(spec, &record, &method, verify).await?;
        self.activate(&record)?;
        placed.disarm();
        record.active = true;
        Ok(record)
    }

    fn launch_for(&self, spec: &AgentSpec, record: &InstalledRecord) -> Result<ResolvedLaunch, InstallError> {
        let state = AgentState {
            enabled: true,
            pinned_version: None,
            hold: false,
            source_preference: SourcePreference::Managed,
            method: None,
            args: None,
            env: std::collections::BTreeMap::new(),
            secret_names: Vec::new(),
        };
        self.resolver
            .resolve(spec, &state, Some(record), &NoSecrets)
            .map_err(|e| InstallError::VerifyFailed(e.to_string()))
    }

    /// The same build was installed before, was re-verified by the caller, and now becomes active.
    fn finish_existing(
        &self,
        id: &AgentId,
        mut record: InstalledRecord,
    ) -> Result<InstalledRecord, InstallError> {
        let _ = id;
        self.activate(&record)?;
        record.active = true;
        Ok(record)
    }

    /// The mandatory verification of one placed record: the light probe first, then the caller's verifier.
    async fn verify_record(
        &self,
        spec: &AgentSpec,
        record: &InstalledRecord,
        method: &InstallSpec,
        verify: Option<&dyn Verifier>,
    ) -> Result<(), InstallError> {
        self.light_verify(spec, record, method).await?;
        if let Some(verifier) = verify {
            let launch = self.launch_for(spec, record)?;
            verifier.verify(&launch).await.map_err(InstallError::VerifyFailed)?;
        }
        Ok(())
    }

    /// The built-in probe every install passes before activation: the program exists and is executable,
    /// a binary's recorded checksum still matches its pin, and the program answers `--version` — or, for
    /// programs that answer that poorly, completes a light ACP handshake (`initialize` only).
    async fn light_verify(
        &self,
        spec: &AgentSpec,
        record: &InstalledRecord,
        method: &InstallSpec,
    ) -> Result<(), InstallError> {
        let program = record.program_path();
        if !is_executable_file(&program) {
            return Err(InstallError::VerifyFailed(format!(
                "the installed program {} is missing or not executable",
                program.display()
            )));
        }
        if let InstallSpec::Binary(binary) = method
            && let Some(target) = binary.targets.get(&record.platform)
            && let Some(expected) = &target.sha256
        {
            let actual = record.sha256.as_deref().unwrap_or("missing");
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(InstallError::VerifyFailed(format!(
                    "binary checksum mismatch: expected {expected}, the install record has {actual}"
                )));
            }
        }
        let launch = self.launch_for(spec, record)?;
        if version_probe(&launch).await {
            return Ok(());
        }
        let opts = ProbeOptions { timeout: Duration::from_secs(5), new_session: false };
        match AcpProbe::run(launch.command.clone(), record.dir.clone(), opts).await {
            Ok(_) => Ok(()),
            Err(err) => Err(InstallError::VerifyFailed(format!(
                "the installed program failed its verification probe (--version and ACP handshake): {err}"
            ))),
        }
    }

    fn place(&self, id: &AgentId, version: &str) -> PathBuf {
        self.layout.install_dir(id, version, &self.platform)
    }

    fn activate(&self, record: &InstalledRecord) -> Result<(), InstallError> {
        let active = Active { version: record.version.clone(), platform: record.platform.clone() };
        write_active(&self.layout, &record.agent_id, &active)
    }
}

fn check_name(name: &str) -> Result<(), InstallError> {
    if is_plain(name) { Ok(()) } else { Err(InstallError::InvalidName(name.to_owned())) }
}

fn method_of(spec: &InstallSpec) -> InstallMethod {
    match spec {
        InstallSpec::Binary(_) => InstallMethod::Binary,
        InstallSpec::Npm(_) => InstallMethod::Npm,
        InstallSpec::Uv(_) => InstallMethod::Uv,
        InstallSpec::Script(_) => InstallMethod::Script,
    }
}

/// The version a method pins, if it pins one (scripts pin none).
fn pinned_version_of(spec: &InstallSpec) -> Option<String> {
    match spec {
        InstallSpec::Binary(binary) => Some(binary.version.clone()),
        InstallSpec::Npm(npm) => Some(npm.version.clone()),
        InstallSpec::Uv(uv) => Some(crate::uv::pinned_version(&uv.version)),
        InstallSpec::Script(_) => None,
    }
}

/// The version a successful install must report: the requested one, else the pin.
fn expected_version(method: &InstallSpec, opts: &InstallOptions) -> Option<String> {
    opts.version.clone().or_else(|| pinned_version_of(method))
}

/// The method to actually run for `opts.version`: the entry's own for the pin, a retargeted clone for an
/// accepted unreviewed npm or uv version (its integrity pin belongs to the old version, so it is dropped),
/// and an honest error where the entry carries no artifact for the requested version (binary).
fn effective_method<'a>(
    method: &'a InstallSpec,
    opts: &InstallOptions,
) -> Result<Cow<'a, InstallSpec>, InstallError> {
    let Some(requested) = &opts.version else { return Ok(Cow::Borrowed(method)) };
    let pinned = pinned_version_of(method);
    if pinned.as_deref() == Some(requested.as_str()) {
        return Ok(Cow::Borrowed(method));
    }
    if !opts.accept_unreviewed {
        return Err(InstallError::UnreviewedVersion {
            requested: requested.clone(),
            pinned: pinned.unwrap_or_else(|| "none (script)".to_owned()),
        });
    }
    match method {
        InstallSpec::Npm(npm) => {
            let mut npm = npm.clone();
            npm.version.clone_from(requested);
            npm.integrity = None;
            Ok(Cow::Owned(InstallSpec::Npm(npm)))
        }
        InstallSpec::Uv(uv) => {
            let mut uv = uv.clone();
            uv.version.clone_from(requested);
            Ok(Cow::Owned(InstallSpec::Uv(uv)))
        }
        InstallSpec::Binary(_) => Err(InstallError::VersionUnavailable {
            requested: requested.clone(),
            pinned: pinned.unwrap_or_default(),
        }),
        // A script installs whatever its URL serves today; the post-build version check decides honestly.
        InstallSpec::Script(_) => Ok(Cow::Borrowed(method)),
    }
}

/// `<program> --version` with the launch's allowlisted environment only, within 3 s.
async fn version_probe(launch: &ResolvedLaunch) -> bool {
    let mut cmd = tokio::process::Command::new(&launch.command.program);
    cmd.arg("--version")
        .env_clear()
        .envs(launch.command.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    matches!(tokio::time::timeout(Duration::from_secs(3), cmd.output()).await, Ok(Ok(out)) if out.status.success())
}

#[cfg(unix)]
fn is_executable_file(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &std::path::Path) -> bool {
    path.is_file()
}

/// The method to run: the forced one, else the first runnable that is not a script, else a script that is the only
/// entry.
fn choose<'a>(
    spec: &'a AgentSpec,
    platform: &str,
    forced: Option<InstallMethod>,
) -> Result<&'a InstallSpec, InstallError> {
    let runnable = |m: &InstallSpec| match m {
        InstallSpec::Binary(b) => b.targets.contains_key(platform),
        _ => true,
    };
    let found = match forced {
        Some(want) => spec.install.iter().find(|m| method_of(m) == want && runnable(m)),
        None => {
            spec.install.iter().find(|m| method_of(m) != InstallMethod::Script && runnable(m)).or_else(|| {
                spec.install.iter().find(|m| spec.install.len() == 1 && method_of(m) == InstallMethod::Script)
            })
        }
    };
    found.ok_or(InstallError::Unsupported("no install method of this entry runs on this platform"))
}
