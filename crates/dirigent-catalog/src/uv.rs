//! Pinned, isolated `uv tool install` runs: one tool directory per agent, no user configuration, no source builds
//! unless the entry allows them. uv offers no package hash, so the pin is the exact version only.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use dirigent_types::catalog::UvSpec;
use tokio::process::Command;

use crate::fetch::Progress;
use crate::install_error::InstallError;
use crate::npm::InstallEnv;
use crate::runtime::RuntimeId;
use crate::script::{proxy_vars, tail};

/// A finished uv install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UvInstalled {
    /// The program: `<dest>/uv/bin/<cmd>`.
    pub program: PathBuf,
    /// The exact version of the package, taken from the pin.
    pub version: String,
}

/// Installs the pinned package into `dest/uv` with the managed uv.
///
/// # Errors
///
/// Returns [`InstallError`] for a runtime that cannot be provided, a failing uv run, or a program that is missing
/// ([`InstallError::BinMissing`]) or not unique ([`InstallError::AmbiguousCommand`]).
pub async fn install_uv(
    env: &InstallEnv,
    spec: &UvSpec,
    dest: &Path,
    progress: &dyn Fn(Progress),
) -> Result<UvInstalled, InstallError> {
    let uv = env.runtimes.ensure(RuntimeId::Uv, None, progress).await?;
    let root = dest.join("uv");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(dest)?;
    let mut command = Command::new(&uv.program);
    command.args(install_args(spec)).current_dir(dest).env_clear().stdin(Stdio::null()).kill_on_drop(true);
    for (key, value) in install_env(env, &root, &uv.bin_dir) {
        command.env(key, value);
    }
    let output = output_retrying(&mut command).await?;
    if !output.status.success() {
        let stderr = tail(&String::from_utf8_lossy(&output.stderr));
        return Err(InstallError::Uv { step: "tool install", stderr });
    }
    let program = resolve_program(spec, &bin_dir)?;
    Ok(UvInstalled { program, version: pinned_version(&spec.version) })
}

/// Runs the command, trying again a few times when the kernel reports the program as busy: a program written a
/// moment ago can still be open for writing in a process that another thread forked.
async fn output_retrying(command: &mut Command) -> std::io::Result<std::process::Output> {
    let mut attempt = 0;
    loop {
        match command.output().await {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 10 => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            other => return other,
        }
    }
}

/// The arguments of `uv tool install`, in the order the design fixes.
#[must_use]
pub fn install_args(spec: &UvSpec) -> Vec<String> {
    let mut args = vec!["tool".to_owned(), "install".to_owned(), "--no-config".to_owned()];
    if !spec.allow_build {
        args.push("--no-build".to_owned());
    }
    args.push(format!("{}=={}", spec.package, pinned_version(&spec.version)));
    if let Some(python) = &spec.python {
        args.push("--python".to_owned());
        args.push(python.clone());
    }
    args
}

/// The complete environment of a uv run: a `PATH`, the four `UV_*` directories, `HOME` when the environment sets
/// one, and the proxy variables. Nothing else is inherited.
fn install_env(env: &InstallEnv, root: &Path, uv_bin: &Path) -> Vec<(String, std::ffi::OsString)> {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![uv_bin.to_path_buf()];
    paths.extend(std::env::split_paths(&inherited));
    let path = std::env::join_paths(paths).unwrap_or(inherited);
    let mut vars: Vec<(String, std::ffi::OsString)> = vec![
        ("PATH".to_owned(), path),
        ("UV_TOOL_DIR".to_owned(), root.join("tools").into()),
        ("UV_TOOL_BIN_DIR".to_owned(), root.join("bin").into()),
        ("UV_CACHE_DIR".to_owned(), env.data_dir.join("cache").join("uv").into()),
        ("UV_PYTHON_INSTALL_DIR".to_owned(), env.data_dir.join("runtimes").join("python").into()),
    ];
    if let Some(home) = env.home.clone().or_else(|| std::env::var_os("HOME").map(PathBuf::from)) {
        vars.push(("HOME".to_owned(), home.into()));
    }
    vars.extend(proxy_vars());
    vars
}

/// The version of a pin: `==1.2.3`, `pkg==1.2.3`, `pkg@1.2.3` and plain `1.2.3` all give `1.2.3`.
#[must_use]
pub fn pinned_version(text: &str) -> String {
    let rest = match (text.rfind("=="), text.rfind('@')) {
        (Some(i), _) => &text[i + 2..],
        (None, Some(i)) => &text[i + 1..],
        (None, None) => text,
    };
    rest.trim().to_owned()
}

/// `cmd` when the entry names one, else the one executable in `uv/bin`.
fn resolve_program(spec: &UvSpec, bin_dir: &Path) -> Result<PathBuf, InstallError> {
    if let Some(cmd) = &spec.cmd {
        let program = bin_dir.join(cmd);
        let plain = Path::new(cmd).components().count() == 1 && !cmd.contains("..");
        return if plain && is_executable(&program) {
            Ok(program)
        } else {
            Err(InstallError::BinMissing { package: spec.package.clone(), bin: cmd.clone() })
        };
    }
    let mut found: Vec<String> = std::fs::read_dir(bin_dir)?
        .filter_map(Result::ok)
        .filter(|e| is_executable(&e.path()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    found.sort();
    match found.len() {
        0 => Err(InstallError::BinMissing { package: spec.package.clone(), bin: spec.package.clone() }),
        1 => Ok(bin_dir.join(&found[0])),
        _ => Err(InstallError::AmbiguousCommand { package: spec.package.clone(), candidates: found }),
    }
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
