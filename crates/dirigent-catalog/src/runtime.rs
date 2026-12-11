//! Managed runtimes: the pinned Node.js and uv downloads that install steps may need.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use dirigent_types::catalog::ArchiveFormat;
use serde::{Deserialize, Serialize};

use crate::archive::{UnpackLimits, unpack};
use crate::builtin::Catalog;
use crate::fetch::{Downloader, FetchRequest, Progress};
use crate::install_error::InstallError;
use crate::platform::PlatformKey;
use crate::range::node_range_satisfied;

/// The runtimes Dirigent can manage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeId {
    /// Node.js, for npm-distributed agents.
    Node,
    /// uv, for Python-distributed agents.
    Uv,
}

/// A pinned runtime release with one download per platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSpec {
    /// Which runtime this is.
    pub id: RuntimeId,
    /// Exact version.
    pub version: String,
    /// The npm version bundled with it, for Node.
    #[serde(default)]
    pub npm: Option<String>,
    /// Downloads by platform key.
    pub targets: BTreeMap<String, RuntimeTarget>,
}

/// One platform's runtime download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeTarget {
    /// HTTPS URL.
    pub url: String,
    /// SHA-256, 64 lowercase hex digits.
    pub sha256: String,
    /// Archive format.
    pub format: ArchiveFormat,
    /// Path of the program inside the unpacked tree.
    pub cmd: String,
    /// Directory inside the unpacked tree that holds the binaries.
    pub bin_dir: String,
}

/// How managed runtimes are provided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeMode {
    /// Download the pinned runtime into the data directory and verify it by checksum.
    Managed,
    /// Use `node` and `npm` from the search path, when they satisfy the entry's range. Nothing is downloaded.
    System,
}

/// A runtime that is installed and ready to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeHandle {
    /// The pinned version of the runtime.
    pub version: String,
    /// Directory holding the runtime's binaries. Prepended to `PATH` when an npm agent runs.
    pub bin_dir: PathBuf,
    /// The runtime's program, such as `node`.
    pub program: PathBuf,
    /// The npm that runs with it: beside `node` for a managed runtime, or the one found on the search path.
    pub npm: PathBuf,
}

/// Installs and finds the managed runtimes under `root/<id>/<version>/<platform>/`.
#[derive(Debug, Clone)]
pub struct Runtimes {
    root: PathBuf,
    catalog: Arc<Catalog>,
    downloader: Arc<Downloader>,
    mode: RuntimeMode,
    /// The search path system mode uses instead of the process's `PATH`, when set. Tests use it.
    system_path: Option<OsString>,
}

impl Runtimes {
    /// Creates the store. Nothing is downloaded until [`Runtimes::ensure`] is called.
    #[must_use]
    pub fn new(root: PathBuf, catalog: Arc<Catalog>, downloader: Arc<Downloader>, mode: RuntimeMode) -> Self {
        Self { root, catalog, downloader, mode, system_path: None }
    }

    /// The downloader the runtimes use. Install steps that fetch their own artifacts (scripts) share its cache.
    #[must_use]
    pub fn downloader(&self) -> &Arc<Downloader> {
        &self.downloader
    }

    /// Searches this `PATH` instead of the process's, in system mode. No process-wide state is changed.
    #[must_use]
    pub fn with_system_path(mut self, path: OsString) -> Self {
        self.system_path = Some(path);
        self
    }

    /// Returns a usable runtime for `id`. Managed mode downloads and verifies the pin when it is missing. System mode
    /// uses `node` and `npm` from the search path. For Node, `required` is the entry's `node` range, and the version
    /// must satisfy it in either mode.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError`] for a fetch or archive failure, an invalid program, a missing system program, or a
    /// Node version outside `required`.
    pub async fn ensure(
        &self,
        id: RuntimeId,
        required: Option<&str>,
        progress: &dyn Fn(Progress),
    ) -> Result<RuntimeHandle, InstallError> {
        let handle = match self.mode {
            RuntimeMode::System => self.system(id, required).await?,
            RuntimeMode::Managed => self.managed(id, progress).await?,
        };
        check_range(id, required, &handle.version)?;
        Ok(handle)
    }

    /// Downloads, verifies and unpacks the managed runtime, unless it is already installed.
    ///
    /// A checksum mismatch installs nothing. An installed runtime is found again without any network request.
    async fn managed(
        &self,
        id: RuntimeId,
        progress: &dyn Fn(Progress),
    ) -> Result<RuntimeHandle, InstallError> {
        let (spec, target, platform) = self.target(id)?;
        let dir = self.dir(id, &spec.version, platform);
        if let Some(handle) = handle_in(&dir, &spec.version, &target) {
            return Ok(handle);
        }
        check_rel(name(id), &target.cmd)?;
        check_rel(name(id), &target.bin_dir)?;
        let fetched = self
            .downloader
            .fetch(
                FetchRequest {
                    url: target.url.clone(),
                    sha256: Some(target.sha256.clone()),
                    label: format!("{} {}", name(id), spec.version),
                },
                progress,
            )
            .await?;
        let staging = dir.with_file_name(format!(".staging-{}", platform.as_str()));
        if staging.exists() {
            std::fs::remove_dir_all(&staging)?;
        }
        let raw_name = Path::new(&target.cmd).file_name().and_then(|n| n.to_str()).unwrap_or(name(id));
        let outcome =
            unpack(&fetched.path, archive_format(target.format), &staging, raw_name, UnpackLimits::default())
                .map_err(InstallError::from)
                .and_then(|_| finish(name(id), &staging, &dir, &target));
        if outcome.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        outcome?;
        handle_in(&dir, &spec.version, &target).ok_or(InstallError::RuntimeInvalid {
            id: name(id),
            reason: "the program is missing after unpacking",
        })
    }

    /// The usable runtime for `id` if there is one: managed and installed, or found on the search path, and within
    /// `required` for Node. Never downloads.
    pub async fn find(&self, id: RuntimeId, required: Option<&str>) -> Option<RuntimeHandle> {
        let handle = match self.mode {
            RuntimeMode::System => self.system(id, required).await.ok()?,
            RuntimeMode::Managed => self.managed_installed(id)?,
        };
        check_range(id, required, &handle.version).ok()?;
        Some(handle)
    }

    /// The managed install that is already on disk.
    fn managed_installed(&self, id: RuntimeId) -> Option<RuntimeHandle> {
        let (spec, target, platform) = self.target(id).ok()?;
        handle_in(&self.dir(id, &spec.version, platform), &spec.version, &target)
    }

    /// The `node` and `npm` on the search path. A missing `node` names the entry's range when there is one.
    async fn system(&self, id: RuntimeId, required: Option<&str>) -> Result<RuntimeHandle, InstallError> {
        if id != RuntimeId::Node {
            return Err(InstallError::Unsupported("system mode is only implemented for node"));
        }
        let Some(program) = self.which("node") else {
            return Err(match required {
                Some(range) => {
                    InstallError::NeedsRuntime { range: range.to_owned(), have: "none".to_owned() }
                }
                None => InstallError::SystemMissing { program: "node" },
            });
        };
        let Some(npm) = self.which("npm") else {
            return Err(InstallError::SystemMissing { program: "npm" });
        };
        let version = system_version(&program).await?;
        let bin_dir = program.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        Ok(RuntimeHandle { version, bin_dir, program, npm })
    }

    /// The first executable `name` on the search path: the injected one, else the process's `PATH`.
    fn which(&self, name: &str) -> Option<PathBuf> {
        let path = self.system_path.clone().or_else(|| std::env::var_os("PATH"))?;
        std::env::split_paths(&path).map(|dir| dir.join(name)).find(|candidate| is_executable(candidate))
    }

    /// The catalog's pin and download for this id on this host.
    fn target(&self, id: RuntimeId) -> Result<(RuntimeSpec, RuntimeTarget, PlatformKey), InstallError> {
        let spec = self
            .catalog
            .runtime(id)
            .cloned()
            .ok_or(InstallError::Unsupported("the runtime is missing from the catalog"))?;
        let platform = PlatformKey::host()
            .ok_or(InstallError::Unsupported("no managed runtime exists for this platform"))?;
        let target = spec
            .targets
            .get(platform.as_str())
            .cloned()
            .ok_or(InstallError::Unsupported("no managed runtime exists for this platform"))?;
        Ok((spec, target, platform))
    }

    fn dir(&self, id: RuntimeId, version: &str, platform: PlatformKey) -> PathBuf {
        self.root.join(name(id)).join(version).join(platform.as_str())
    }
}

fn name(id: RuntimeId) -> &'static str {
    match id {
        RuntimeId::Node => "node",
        RuntimeId::Uv => "uv",
    }
}

fn archive_format(format: ArchiveFormat) -> crate::archive::ArchiveFormat {
    match format {
        ArchiveFormat::TarGz => crate::archive::ArchiveFormat::TarGz,
        ArchiveFormat::TarBz2 => crate::archive::ArchiveFormat::TarBz2,
        ArchiveFormat::Zip => crate::archive::ArchiveFormat::Zip,
        ArchiveFormat::Raw => crate::archive::ArchiveFormat::Raw,
    }
}

/// The handle of an installed runtime whose program exists under `dir`.
fn handle_in(dir: &Path, version: &str, target: &RuntimeTarget) -> Option<RuntimeHandle> {
    let program = dir.join(&target.cmd);
    program.is_file().then(|| RuntimeHandle {
        version: version.to_owned(),
        bin_dir: dir.join(&target.bin_dir),
        program,
        npm: dir.join(&target.bin_dir).join("npm"),
    })
}

/// Refuses a Node version that the entry's range does not allow. Other runtimes have no range to check.
fn check_range(id: RuntimeId, required: Option<&str>, version: &str) -> Result<(), InstallError> {
    if let (RuntimeId::Node, Some(range)) = (id, required)
        && !node_range_satisfied(range, version)?
    {
        return Err(InstallError::NeedsRuntime { range: range.to_owned(), have: version.to_owned() });
    }
    Ok(())
}

/// Runs `node --version` and returns the version without its leading `v`. The probe runs with a cleared
/// environment plus the minimal base only, so a system `node` never reads the server's secrets.
async fn system_version(program: &Path) -> Result<String, InstallError> {
    let output = tokio::process::Command::new(program)
        .arg("--version")
        .env_clear()
        .envs(crate::agent_env::minimal_os())
        .output()
        .await?;
    if !output.status.success() {
        return Err(InstallError::RuntimeInvalid { id: "node", reason: "`node --version` failed" });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().trim_start_matches('v').to_owned())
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

/// Refuses a catalog path that is absolute or climbs out of the runtime tree.
fn check_rel(id: &'static str, rel: &str) -> Result<(), InstallError> {
    let plain = !rel.is_empty() && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)));
    if plain {
        Ok(())
    } else {
        Err(InstallError::RuntimeInvalid { id, reason: "the catalog path is not a plain relative path" })
    }
}

/// Marks the program executable, then moves the staged tree into its final place.
fn finish(id: &'static str, staging: &Path, dir: &Path, target: &RuntimeTarget) -> Result<(), InstallError> {
    let program = staging.join(&target.cmd);
    if !program.is_file() {
        return Err(InstallError::RuntimeInvalid { id, reason: "the program is not a regular file" });
    }
    make_executable(&program)?;
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::rename(staging, dir)?;
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}
