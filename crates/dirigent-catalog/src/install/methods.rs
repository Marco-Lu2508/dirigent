//! The per-method work of an install: each function builds one version into a directory and reports what it made.

use std::path::Path;

use dirigent_types::catalog::{BinarySpec, ChecksumBy, ChecksumState, NpmSpec, ScriptSpec, UvSpec};
use dirigent_types::ids::AgentId;

use super::record::{RuntimeUsed, sanitize_version, sha256_hex};
use super::{InstallEvents, InstallOptions, Installer};
use crate::archive::{ArchiveFormat as Unpack, UnpackLimits, unpack};
use crate::fetch::{FetchRequest, Progress};
use crate::install_error::InstallError;
use crate::runtime::RuntimeId;
use crate::script::ScriptOpts;
use crate::{install_npm, install_script, install_uv};
use dirigent_types::catalog::{ArchiveFormat, JobPhase};

/// What one method built.
pub(super) struct Built {
    pub version: String,
    pub program: String,
    pub runtime: Option<RuntimeUsed>,
    pub sha256: Option<String>,
    pub integrity: Option<String>,
    pub lockfile_sha256: Option<String>,
    pub checksum: ChecksumState,
}

impl Built {
    fn new(version: String, program: String, checksum: ChecksumState) -> Self {
        Self {
            version,
            program,
            runtime: None,
            sha256: None,
            integrity: None,
            lockfile_sha256: None,
            checksum,
        }
    }
}

fn progress(ev: &dyn InstallEvents) -> impl Fn(Progress) + '_ {
    move |p| ev.progress(p)
}

fn relative(dest: &Path, path: &Path) -> String {
    path.strip_prefix(dest).unwrap_or(path).to_string_lossy().into_owned()
}

/// Downloads, verifies and unpacks the archive for this platform into `dest`.
pub(super) async fn binary(
    inst: &Installer,
    spec: &BinarySpec,
    opts: &InstallOptions,
    dest: &Path,
    ev: &dyn InstallEvents,
) -> Result<Built, InstallError> {
    let target = spec
        .targets
        .get(&inst.platform)
        .ok_or(InstallError::Unsupported("the entry has no download for this platform"))?;
    let plain = !target.cmd.is_empty()
        && Path::new(&target.cmd).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if !plain {
        return Err(InstallError::Unsupported("`cmd` is not a plain relative path"));
    }
    if target.sha256.is_none() && !opts.accept_unverified {
        let text = crate::confirm::binary_text(&target.url);
        if opts.confirm.as_deref() != Some(text.as_str()) {
            return Err(InstallError::ConfirmationRequired { text });
        }
    }
    if opts.offline && !target.sha256.as_deref().is_some_and(|sha| inst.has_local(sha)) {
        return Err(InstallError::Offline { missing: vec![file_name(&target.url)] });
    }
    ev.phase(JobPhase::Download);
    let request = FetchRequest {
        url: target.url.clone(),
        sha256: target.sha256.clone(),
        label: file_name(&target.url),
    };
    let fetched = inst.env.runtimes.downloader().fetch(request, &progress(ev)).await?;
    ev.phase(JobPhase::Extract);
    let format = match target.format {
        ArchiveFormat::TarGz => Unpack::TarGz,
        ArchiveFormat::TarBz2 => Unpack::TarBz2,
        ArchiveFormat::Zip => Unpack::Zip,
        ArchiveFormat::Raw => Unpack::Raw,
    };
    let raw_name = Path::new(&target.cmd).file_name().and_then(|n| n.to_str()).unwrap_or("agent").to_owned();
    let (path, to) = (fetched.path.clone(), dest.to_path_buf());
    tokio::task::spawn_blocking(move || unpack(&path, format, &to, &raw_name, UnpackLimits::default()))
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))??;
    check_program(&dest.join(&target.cmd))?;
    let checksum = match (&target.sha256, spec.checksum_by) {
        (Some(_), ChecksumBy::Maintainer) => ChecksumState::Maintainer,
        (Some(_), ChecksumBy::Publisher) => ChecksumState::Publisher,
        (None, _) => ChecksumState::Recorded,
    };
    let mut built = Built::new(spec.version.clone(), target.cmd.clone(), checksum);
    built.sha256 = Some(fetched.sha256);
    Ok(built)
}

/// `cmd` must be a regular file (not a link), get mode 755 and start with a program's magic bytes.
fn check_program(path: &Path) -> Result<(), InstallError> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(InstallError::Unsupported("`cmd` is not a regular file in the archive"));
    }
    let mut head = [0_u8; 4];
    let read = std::io::Read::read(&mut std::fs::File::open(path)?, &mut head)?;
    let magic = head[..read].starts_with(b"\x7fELF")
        || head[..read].starts_with(b"#!")
        || [
            [0xfe, 0xed, 0xfa, 0xce],
            [0xfe, 0xed, 0xfa, 0xcf],
            [0xce, 0xfa, 0xed, 0xfe],
            [0xcf, 0xfa, 0xed, 0xfe],
            [0xca, 0xfe, 0xba, 0xbe],
        ]
        .iter()
        .any(|m| head[..read] == m[..]);
    if !magic {
        return Err(InstallError::Unsupported(
            "`cmd` does not look like a program (no ELF, Mach-O or #! header)",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Installs the pinned npm package into `dest/npm`.
pub(super) async fn npm(
    inst: &Installer,
    spec: &NpmSpec,
    opts: &InstallOptions,
    dest: &Path,
    ev: &dyn InstallEvents,
) -> Result<Built, InstallError> {
    // The entry's confirmation is enforced here, in the installer — not only in the HTTP layer — so no
    // caller (CLI included) can run the rebuild scripts without echoing the text (or the agent-id alias
    // the installer already translated).
    if let Some(text) = &spec.confirm
        && !opts.accept_unverified
        && opts.confirm.as_deref() != Some(text.as_str())
    {
        return Err(InstallError::ConfirmationRequired { text: text.clone() });
    }
    if opts.offline {
        let mut missing = Vec::new();
        if inst.env.runtimes.find(RuntimeId::Node, spec.node.as_deref()).await.is_none() {
            missing.push("the managed Node.js runtime".to_owned());
        }
        if !inst.layout.npm_cache().is_dir() {
            missing.push(format!("the npm cache for {}@{}", spec.package, spec.version));
        }
        if !missing.is_empty() {
            return Err(InstallError::Offline { missing });
        }
    }
    ev.phase(JobPhase::Install);
    let done = install_npm(&inst.env, spec, dest, &progress(ev)).await?;
    let lock = std::fs::read(done.prefix.join("package-lock.json")).ok().map(|b| sha256_hex(&b));
    let mut built =
        Built::new(done.version, relative(dest, &done.bin), checksum_of(spec.integrity.is_some()));
    built.integrity = spec.integrity.clone();
    built.lockfile_sha256 = lock;
    built.runtime = runtime_used(inst, RuntimeId::Node, spec.node.as_deref()).await;
    Ok(built)
}

/// Installs the pinned Python package with uv into `dest/uv`.
pub(super) async fn uv(
    inst: &Installer,
    spec: &UvSpec,
    dest: &Path,
    ev: &dyn InstallEvents,
) -> Result<Built, InstallError> {
    ev.phase(JobPhase::Install);
    let done = install_uv(&inst.env, spec, dest, &progress(ev)).await?;
    let mut built = Built::new(done.version, relative(dest, &done.program), ChecksumState::None);
    built.runtime = runtime_used(inst, RuntimeId::Uv, None).await;
    Ok(built)
}

/// Runs the vendor script. The program lives in the agent's `home`, so the record stores it as an absolute path.
pub(super) async fn script(
    inst: &Installer,
    id: &AgentId,
    spec: &ScriptSpec,
    opts: &InstallOptions,
    dest: &Path,
    ev: &dyn InstallEvents,
) -> Result<Built, InstallError> {
    if opts.offline && !spec.sha256.as_deref().is_some_and(|sha| inst.has_local(sha)) {
        return Err(InstallError::Offline { missing: vec![file_name(&spec.url)] });
    }
    ev.phase(JobPhase::Scripts);
    let script_opts = ScriptOpts {
        confirm: opts.confirm.clone(),
        accept_unverified: opts.accept_unverified,
        ..ScriptOpts::default()
    };
    let done = install_script(&inst.env, spec, id, dest, script_opts, &progress(ev)).await?;
    let version = done
        .version
        .as_deref()
        .and_then(|line| line.split_whitespace().rev().find(|t| t.chars().any(|c| c.is_ascii_digit())))
        .map_or_else(|| format!("script-{}", &done.sha256[..8.min(done.sha256.len())]), sanitize_version);
    let state = if done.verified { ChecksumState::Publisher } else { ChecksumState::Recorded };
    let mut built = Built::new(version, done.bin.to_string_lossy().into_owned(), state);
    built.sha256 = Some(done.sha256);
    Ok(built)
}

fn checksum_of(pinned: bool) -> ChecksumState {
    if pinned { ChecksumState::Publisher } else { ChecksumState::None }
}

async fn runtime_used(inst: &Installer, id: RuntimeId, range: Option<&str>) -> Option<RuntimeUsed> {
    let handle = inst.env.runtimes.find(id, range).await?;
    let name = if id == RuntimeId::Node { "node" } else { "uv" };
    Some(RuntimeUsed { id: name.to_owned(), version: handle.version, bin_dir: handle.bin_dir })
}

/// The last path segment of a URL without its query: the name of the artifact.
pub(super) fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(path).to_owned()
}
