//! Isolated, pinned npm installs (ADR 0001): one prefix per agent, `--ignore-scripts`, two empty npm configuration
//! files, and install scripts only for the names in the entry's `scripts` list.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use dirigent_types::catalog::NpmSpec;
use serde_json::{Map, Value, json};
use tokio::process::Command;

use crate::fetch::Progress;
use crate::install_error::InstallError;
use crate::runtime::{RuntimeHandle, RuntimeId, Runtimes};

/// Name of the npm prefix directory inside an install.
const PREFIX_DIR: &str = "npm";

/// What an npm install needs from the data directory and the managed runtimes.
#[derive(Debug, Clone)]
pub struct InstallEnv {
    /// The data directory. The npm cache and the two empty configuration files live under `cache/`.
    pub data_dir: PathBuf,
    /// Registry URL, passed as `--registry`.
    pub registry: String,
    /// Source of the Node runtime.
    pub runtimes: Arc<Runtimes>,
    /// An npm executable to run instead of the runtime's own (tests use a fake npm). `None` runs the runtime's npm.
    pub npm_program: Option<PathBuf>,
    /// `HOME` for npm runs. `None` inherits the process's `HOME`. Tests use it to plant a hostile `.npmrc`.
    pub home: Option<PathBuf>,
}

/// A finished npm install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpmInstalled {
    /// Exact version of the main package, as the lockfile pins it.
    pub version: String,
    /// The program: `<dest>/npm/node_modules/.bin/<bin>`.
    pub bin: PathBuf,
    /// The npm prefix: `<dest>/npm`.
    pub prefix: PathBuf,
}

/// Installs the pinned package and its companions into `dest/npm`, with `--ignore-scripts`.
///
/// Refuses before any npm call when the managed Node does not satisfy the entry's `node` range. A lockfile whose
/// integrity differs from the pin removes `dest` and fails with [`InstallError::Integrity`].
///
/// # Errors
///
/// Returns [`InstallError`] for a runtime that cannot be provided, an unsatisfied range, a failing npm run, an
/// integrity mismatch or a missing program.
pub async fn install_npm(
    env: &InstallEnv,
    spec: &NpmSpec,
    dest: &Path,
    progress: &dyn Fn(Progress),
) -> Result<NpmInstalled, InstallError> {
    let node = ensure_node(env, spec.node.as_deref(), progress).await?;
    let prefix = dest.join(PREFIX_DIR);
    std::fs::create_dir_all(&prefix)?;
    let manifest = manifest(spec);
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| std::io::Error::other(e.to_string()))?;
    std::fs::write(prefix.join("package.json"), text)?;
    write_rc_files(&env.data_dir)?;

    if let Err(stderr) = run_npm(env, &node, &prefix, install_args(env)).await {
        return Err(install_failure(stderr, spec, dest));
    }
    // The pin is checked before any install script can run.
    let version = match verify_lock(&prefix, spec) {
        Ok(version) => version,
        Err(err) => {
            if matches!(err, InstallError::Integrity { .. }) {
                let _ = std::fs::remove_dir_all(dest);
            }
            return Err(err);
        }
    };
    if !spec.scripts.is_empty() {
        let mut args = vec!["rebuild".to_owned()];
        args.extend(spec.scripts.iter().cloned());
        args.push("--foreground-scripts".to_owned());
        run_npm(env, &node, &prefix, args)
            .await
            .map_err(|stderr| InstallError::Npm { step: "rebuild", stderr })?;
    }
    let bin = bin_path(&prefix, spec)?;
    Ok(NpmInstalled { version, bin, prefix })
}

/// Reinstalls from the lockfile saved by [`install_npm`], offline: `npm ci --offline --ignore-scripts`.
///
/// # Errors
///
/// Returns [`InstallError::NoLockfile`] when no lockfile was saved, [`InstallError::Offline`] when the npm cache
/// or the Node runtime is missing, and [`InstallError::Npm`] for any other failure.
pub async fn reinstall_offline(env: &InstallEnv, dest: &Path) -> Result<(), InstallError> {
    let prefix = dest.join(PREFIX_DIR);
    let lock = prefix.join("package-lock.json");
    if !lock.is_file() {
        return Err(InstallError::NoLockfile(lock));
    }
    let node = env
        .runtimes
        .find(RuntimeId::Node, None)
        .await
        .ok_or_else(|| InstallError::Offline { missing: vec!["the managed Node runtime".to_owned()] })?;
    write_rc_files(&env.data_dir)?;
    let mut args: Vec<String> = ["ci", "--offline", "--ignore-scripts"].map(str::to_owned).to_vec();
    args.extend(common_flags(env));
    match run_npm(env, &node, &prefix, args).await {
        Ok(()) => Ok(()),
        Err(stderr) if stderr.contains("ENOTCACHED") => Err(InstallError::Offline {
            missing: vec!["npm cache entries for the saved lockfile".to_owned()],
        }),
        Err(stderr) => Err(InstallError::Npm { step: "ci", stderr }),
    }
}

/// Resolves the Node runtime and checks the entry's `node` range against its version.
async fn ensure_node(
    env: &InstallEnv,
    range: Option<&str>,
    progress: &dyn Fn(Progress),
) -> Result<RuntimeHandle, InstallError> {
    env.runtimes.ensure(RuntimeId::Node, range, progress).await
}

/// The `package.json` of the prefix: exact versions, companions, and `allowScripts` only for `scripts`.
fn manifest(spec: &NpmSpec) -> Value {
    let mut deps = Map::new();
    deps.insert(spec.package.clone(), json!(spec.version));
    for companion in &spec.companions {
        deps.insert(companion.package.clone(), json!(companion.version));
    }
    let allow: Map<String, Value> = spec.scripts.iter().map(|name| (name.clone(), json!(true))).collect();
    json!({
        "name": "dirigent-agent-prefix",
        "private": true,
        "dependencies": deps,
        "allowScripts": allow,
    })
}

/// The shared flags of every npm run: no audit or funding noise, and the cache and registry of this install.
fn common_flags(env: &InstallEnv) -> Vec<String> {
    vec![
        "--no-audit".to_owned(),
        "--no-fund".to_owned(),
        "--no-update-notifier".to_owned(),
        "--loglevel=error".to_owned(),
        "--cache".to_owned(),
        cache_dir(&env.data_dir).display().to_string(),
        "--registry".to_owned(),
        env.registry.clone(),
    ]
}

/// The arguments of `npm install`, in the order the design fixes.
fn install_args(env: &InstallEnv) -> Vec<String> {
    let mut args: Vec<String> =
        ["install", "--ignore-scripts", "--include=optional"].map(str::to_owned).to_vec();
    args.extend(common_flags(env));
    args
}

fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cache").join("npm")
}

fn rc_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cache").join("npm-rc")
}

/// Writes two distinct, empty npm configuration files. Npm then reads no user or global configuration.
fn write_rc_files(data_dir: &Path) -> Result<(), InstallError> {
    let dir = rc_dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("user.npmrc"), "")?;
    std::fs::write(dir.join("global.npmrc"), "")?;
    Ok(())
}

/// Runs npm in `prefix` with the runtime first on `PATH`. On failure returns the last lines of stderr.
///
/// The environment is cleared and rebuilt from the minimal base only: lifecycle scripts (`rebuild`) run
/// package code, so they must never see `DIRIGENT_*`, provider keys or `NODE_OPTIONS` from the server.
async fn run_npm(
    env: &InstallEnv,
    node: &RuntimeHandle,
    prefix: &Path,
    args: Vec<String>,
) -> Result<(), String> {
    let npm = env.npm_program.clone().unwrap_or_else(|| node.npm.clone());
    let mut command = Command::new(&npm);
    command
        .args(&args)
        .current_dir(prefix)
        .env_clear()
        .envs(npm_command_env(&node.bin_dir, &env.data_dir, env.home.as_deref(), &|name| {
            std::env::var_os(name)
        }))
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = output_retrying(&mut command).await.map_err(|e| e.to_string())?;
    if output.status.success() { Ok(()) } else { Err(tail(&String::from_utf8_lossy(&output.stderr))) }
}

/// The whole environment of an npm run: the runtime first on `PATH`, `HOME`, the minimal base
/// (`TMPDIR`, locale) through `lookup`, and the two isolated npmrc files. Nothing else is inherited —
/// in particular no `NODE_OPTIONS`, no `DIRIGENT_*` and no provider keys, for `install` or `rebuild`.
fn npm_command_env(
    node_bin: &Path,
    data_dir: &Path,
    home: Option<&Path>,
    lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(String, std::ffi::OsString)> {
    let rc = rc_dir(data_dir);
    let mut vars: Vec<(String, std::ffi::OsString)> = vec![
        ("PATH".to_owned(), prepend_path(node_bin, lookup("PATH"))),
        ("NPM_CONFIG_USERCONFIG".to_owned(), rc.join("user.npmrc").into_os_string()),
        ("NPM_CONFIG_GLOBALCONFIG".to_owned(), rc.join("global.npmrc").into_os_string()),
    ];
    let home_os = match home {
        Some(home) => Some(home.to_path_buf().into_os_string()),
        None => lookup("HOME"),
    };
    if let Some(home) = home_os {
        vars.push(("HOME".to_owned(), home));
    }
    for name in crate::agent_env::MINIMAL_NAMES {
        if name == "PATH" || name == "HOME" {
            continue;
        }
        if let Some(value) = lookup(name) {
            vars.push((name.to_owned(), value));
        }
    }
    vars
}

/// Runs the command, trying again a few times when the kernel reports the program as busy (`ETXTBSY`): the npm
/// that the runtime install just unpacked can still be open for writing in a process that another thread forked.
/// The same retry exists for uv (`uv.rs`) and for the version probe (`script.rs`); npm was the one spawn without it.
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

/// Maps a failed `npm install` to its error. A tampered tarball fails npm's own integrity check, which removes `dest`.
fn install_failure(stderr: String, spec: &NpmSpec, dest: &Path) -> InstallError {
    if stderr.contains("EINTEGRITY") {
        let _ = std::fs::remove_dir_all(dest);
        return InstallError::Integrity {
            package: spec.package.clone(),
            expected: spec.integrity.clone().unwrap_or_default(),
            actual: "tarball differs from its registry integrity (EINTEGRITY)".to_owned(),
        };
    }
    InstallError::Npm { step: "install", stderr }
}

/// Checks the package's lockfile entry against the pin and returns the locked version.
fn verify_lock(prefix: &Path, spec: &NpmSpec) -> Result<String, InstallError> {
    let raw = std::fs::read_to_string(prefix.join("package-lock.json"))?;
    let lock: Value = serde_json::from_str(&raw).map_err(|e| std::io::Error::other(e.to_string()))?;
    let key = format!("node_modules/{}", spec.package);
    let entry = lock.get("packages").and_then(|p| p.get(key.as_str()));
    let version = entry
        .and_then(|e| e.get("version"))
        .and_then(Value::as_str)
        .unwrap_or(spec.version.as_str())
        .to_owned();
    if let Some(expected) = &spec.integrity {
        let actual = entry.and_then(|e| e.get("integrity")).and_then(Value::as_str).unwrap_or("missing");
        if actual != expected {
            return Err(InstallError::Integrity {
                package: spec.package.clone(),
                expected: expected.clone(),
                actual: actual.to_owned(),
            });
        }
    }
    Ok(version)
}

/// The program path under `node_modules/.bin`. Fails with `BinMissing` when npm did not create it.
fn bin_path(prefix: &Path, spec: &NpmSpec) -> Result<PathBuf, InstallError> {
    let name = bin_name(prefix, spec);
    let bin = prefix.join("node_modules").join(".bin").join(&name);
    if bin.exists() {
        Ok(bin)
    } else {
        Err(InstallError::BinMissing { package: spec.package.clone(), bin: name })
    }
}

/// The program name: the entry's `bin`, else the package's `package.json` `bin` (a string names the package, an
/// object names its first key), else the package's own name.
fn bin_name(prefix: &Path, spec: &NpmSpec) -> String {
    if let Some(bin) = &spec.bin {
        return bin.clone();
    }
    let base = spec.package.rsplit('/').next().unwrap_or(spec.package.as_str()).to_owned();
    let manifest = prefix.join("node_modules").join(&spec.package).join("package.json");
    let Ok(text) = std::fs::read_to_string(manifest) else { return base };
    let Ok(value) = serde_json::from_str::<Value>(&text) else { return base };
    match value.get("bin") {
        Some(Value::Object(map)) => map.keys().next().cloned().unwrap_or(base),
        _ => base,
    }
}

/// `bin_dir` first, then the inherited `PATH`: agents still find `git` and friends.
fn prepend_path(bin_dir: &Path, inherited: Option<std::ffi::OsString>) -> std::ffi::OsString {
    let inherited = inherited.unwrap_or_default();
    let mut paths = vec![bin_dir.to_path_buf()];
    paths.extend(std::env::split_paths(&inherited));
    std::env::join_paths(paths).unwrap_or(inherited)
}

/// The last 20 lines of npm's stderr, which is enough to explain a failure.
fn tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let start = lines.len().saturating_sub(20);
    lines[start..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `NODE_OPTIONS`, `DIRIGENT_*` and provider keys of the server never reach an npm run — the
    /// synthetic lookup stands in for the process environment, exactly as the ACP env tests do it.
    #[test]
    fn npm_env_is_the_minimal_allowlist_without_server_secrets() {
        let server: Vec<(&str, &str)> = vec![
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/home/operator"),
            ("TMPDIR", "/tmp"),
            ("LANG", "en_US.UTF-8"),
            ("NODE_OPTIONS", "--require /tmp/evil.js"),
            ("DIRIGENT_TOKEN", "pairing-secret"),
            ("DIRIGENT_SECRET_KEY", "store-key"),
            ("ANTHROPIC_API_KEY", "provider-key"),
        ];
        let lookup = |name: &str| {
            server.iter().find(|(key, _)| *key == name).map(|(_, value)| std::ffi::OsString::from(value))
        };
        let vars = npm_command_env(Path::new("/data/runtimes/node/bin"), Path::new("/data"), None, &lookup);
        let names: Vec<&str> = vars.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            names,
            ["PATH", "NPM_CONFIG_USERCONFIG", "NPM_CONFIG_GLOBALCONFIG", "HOME", "TMPDIR", "LANG"]
        );
        for blocked in ["NODE_OPTIONS", "DIRIGENT_TOKEN", "DIRIGENT_SECRET_KEY", "ANTHROPIC_API_KEY"] {
            assert!(!names.contains(&blocked), "{blocked} must not reach npm");
        }
        assert!(
            vars.iter().all(|(_, value)| !value.to_string_lossy().contains("evil")
                && !value.to_string_lossy().contains("pairing-secret")
                && !value.to_string_lossy().contains("provider-key")),
            "no server secret value in the npm environment: {vars:?}"
        );
        let path = vars.iter().find(|(key, _)| key == "PATH").map(|(_, value)| value.clone()).expect("PATH");
        assert!(path.to_string_lossy().starts_with("/data/runtimes/node/bin:"), "{path:?}");
    }
}
