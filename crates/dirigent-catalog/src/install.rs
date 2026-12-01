//! The installer: one immutable install per version, built in staging, verified, then made active atomically.

mod manage;
mod methods;
mod record;

use std::path::PathBuf;
use std::sync::Arc;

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

/// Checks a freshly installed version before it becomes active. In production this is the ACP handshake.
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
    /// Use only what is in the cache and the seed directories.
    pub offline: bool,
    /// The text the user echoed back for a script or an unchecked download.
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

    /// Installs the version the entry pins and makes it active once `verify` accepts it.
    ///
    /// The version is built in a staging directory (uv builds in place, because its environments hold absolute
    /// paths), moved to `<version>/<platform>/`, verified, and only then written to `active.json`. A failed check
    /// removes the new version; the previous one stays active. A cancelled (dropped) install leaves no staging.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError`]: [`Busy`](InstallError::Busy) when another operation holds the agent's lock,
    /// [`VerifyFailed`](InstallError::VerifyFailed) when `verify` refuses, and the method's own errors.
    pub async fn install(
        &self,
        spec: &AgentSpec,
        opts: InstallOptions,
        verify: Option<&dyn Verifier>,
        ev: &dyn InstallEvents,
    ) -> Result<InstalledRecord, InstallError> {
        let id = &spec.id;
        check_name(id.as_str())?;
        ev.phase(JobPhase::Resolve);
        let method = choose(spec, &self.platform, opts.method)?;
        let _lock = AgentLock::acquire(&self.layout, id)?;
        let staging = self.layout.staging_dir(id);
        let mut work = DirGuard::new(staging.clone());
        std::fs::create_dir_all(&staging)?;
        let (dest, in_place) = match method {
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
        let built = match method {
            InstallSpec::Binary(b) => methods::binary(self, b, &opts, &dest, ev).await?,
            InstallSpec::Npm(n) => methods::npm(self, n, &opts, &dest, ev).await?,
            InstallSpec::Uv(u) => methods::uv(self, u, &dest, ev).await?,
            InstallSpec::Script(s) => methods::script(self, id, s, &opts, &dest, ev).await?,
        };
        check_name(&built.version)?;
        let target = self.place(id, &built.version);
        if dest != target
            && let Some(existing) = read_record(&target)
        {
            return self.finish_existing(id, existing);
        }
        let mut record = InstalledRecord {
            agent_id: id.clone(),
            version: built.version,
            platform: self.platform.clone(),
            method: method_of(method),
            program: built.program,
            spec_digest: sha256_hex(serde_json::to_string(method).unwrap_or_default().as_bytes()),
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
        if let Some(verifier) = verify {
            ev.phase(JobPhase::Check);
            let launch = self.launch_for(spec, &record)?;
            verifier.verify(&launch).await.map_err(InstallError::VerifyFailed)?;
        }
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

    /// The version was installed before: keep it and make it active.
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
