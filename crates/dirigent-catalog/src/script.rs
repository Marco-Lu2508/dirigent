//! Vendor install scripts: fetched into the download cache, verified when pinned, confirmed by the user when not,
//! and run with an environment built from scratch (`HOME`, a minimal `PATH`, proxy variables, nothing else).

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use dirigent_types::catalog::ScriptSpec;
use dirigent_types::ids::AgentId;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::fetch::{FetchRequest, Progress};
use crate::install_error::InstallError;
use crate::npm::InstallEnv;
use crate::runtime::RuntimeId;

/// Directories every script may use: system tools only.
const SYSTEM_PATH: [&str; 3] = ["/usr/local/bin", "/usr/bin", "/bin"];

/// The proxy variables a script inherits, in both spellings.
const PROXY_VARS: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

/// How the user answered the questions an install script raises, and how long it may run.
#[derive(Debug, Clone)]
pub struct ScriptOpts {
    /// The confirmation text the user echoed back. It must equal the entry's `confirm` text.
    pub confirm: Option<String>,
    /// The user accepts a script that has no pinned sha256. Its computed hash is returned for recording.
    pub accept_unverified: bool,
    /// The script is killed, with its children, after this long. The design's default is 10 minutes.
    pub timeout: Duration,
}

impl Default for ScriptOpts {
    fn default() -> Self {
        Self { confirm: None, accept_unverified: false, timeout: Duration::from_secs(600) }
    }
}

/// A finished script install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptInstalled {
    /// The program, below the agent's `HOME`.
    pub bin: PathBuf,
    /// The sha256 of the script that ran. For an unpinned script this is what the install record stores.
    pub sha256: String,
    /// True when the script matched a pinned sha256; false when it ran on trust (confirmation or acceptance).
    pub verified: bool,
    /// What `<bin> --version` printed (first line), when it answered within 5 s.
    pub version: Option<String>,
}

/// Fetches, verifies and runs the install script for `agent`, with `dest` as its working directory.
///
/// A pinned script is checked before it runs. An unpinned one needs `opts.confirm` equal to the entry's text or
/// `opts.accept_unverified`; without either nothing is downloaded or run. Output lines reach `progress` as a
/// running byte count (`downloaded`, no `total`) and the last lines are kept for errors.
///
/// # Errors
///
/// Returns [`InstallError`] for a missing confirmation, a failed fetch or checksum, a failing or timed-out script,
/// or a missing program below `HOME`.
pub async fn install_script(
    env: &InstallEnv,
    spec: &ScriptSpec,
    agent: &AgentId,
    dest: &Path,
    opts: ScriptOpts,
    progress: &dyn Fn(Progress),
) -> Result<ScriptInstalled, InstallError> {
    check_plain(agent.as_str())?;
    check_relative(&spec.bin)?;
    if spec.sha256.is_none() {
        let text = confirm_text(spec);
        let confirmed = opts.confirm.as_deref() == Some(text.as_str());
        if !confirmed && !opts.accept_unverified {
            return Err(InstallError::ConfirmationRequired { text });
        }
    }
    let request = FetchRequest {
        url: spec.url.clone(),
        sha256: spec.sha256.clone(),
        label: format!("install script of {agent}"),
    };
    let fetched = env.runtimes.downloader().fetch(request, progress).await?;
    let home = env.data_dir.join("agents").join(agent.as_str()).join("home");
    std::fs::create_dir_all(&home)?;
    std::fs::create_dir_all(dest)?;
    let mut command = Command::new(&spec.shell);
    command.arg(&fetched.path).args(&spec.args).current_dir(dest).env_clear();
    for (key, value) in script_env(env, &home).await {
        command.env(key, value);
    }
    run(command, opts.timeout, progress).await?;
    let bin = home.join(&spec.bin);
    if !is_executable(&bin) {
        return Err(InstallError::BinMissing { package: agent.to_string(), bin: spec.bin.clone() });
    }
    let version = version_of(&bin, &home).await;
    Ok(ScriptInstalled { bin, sha256: fetched.sha256, verified: spec.sha256.is_some(), version })
}

/// The text the user must echo: the entry's `confirm`, else a sentence naming the script's URL.
fn confirm_text(spec: &ScriptSpec) -> String {
    crate::confirm::script_text(spec)
}

/// The proxy variables set in this process, to pass on unchanged.
pub(crate) fn proxy_vars() -> Vec<(String, OsString)> {
    PROXY_VARS.iter().filter_map(|name| std::env::var_os(name).map(|v| ((*name).to_owned(), v))).collect()
}

/// The script's whole environment: `HOME`, `PATH` (managed runtimes, then system directories) and proxy variables.
async fn script_env(env: &InstallEnv, home: &Path) -> Vec<(String, OsString)> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for id in [RuntimeId::Node, RuntimeId::Uv] {
        if let Some(handle) = env.runtimes.find(id, None).await {
            dirs.push(handle.bin_dir);
        }
    }
    dirs.extend(SYSTEM_PATH.iter().map(PathBuf::from));
    let mut vars = vec![("HOME".to_owned(), home.as_os_str().to_owned())];
    if let Ok(path) = std::env::join_paths(dirs) {
        vars.push(("PATH".to_owned(), path));
    }
    vars.extend(proxy_vars());
    vars
}

/// Runs the command with output streamed to `progress` and a hard time limit that kills the whole process group.
async fn run(mut command: Command, limit: Duration, progress: &dyn Fn(Progress)) -> Result<(), InstallError> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn()?;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(tokio::spawn(pump(out, tx.clone())));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(tokio::spawn(pump(err, tx.clone())));
    }
    drop(tx);
    let deadline = Instant::now() + limit;
    let mut lines: Vec<String> = Vec::new();
    let mut bytes = 0u64;
    let mut timed_out = false;
    loop {
        tokio::select! {
            line = rx.recv() => {
                let Some(line) = line else { break };
                bytes += line.len() as u64 + 1;
                progress(Progress { downloaded: bytes, total: None });
                lines.push(line);
            }
            () = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                break;
            }
        }
    }
    let status = if timed_out { None } else { tokio::time::timeout_at(deadline, child.wait()).await.ok() };
    let Some(status) = status else {
        kill_group(&mut child).await;
        for reader in &readers {
            reader.abort();
        }
        return Err(InstallError::Timeout {
            secs: limit.as_secs().max(u64::from(limit.subsec_millis() > 0)),
        });
    };
    let status = status?;
    if status.success() {
        return Ok(());
    }
    let start = lines.len().saturating_sub(20);
    Err(InstallError::Script { code: status.code(), tail: lines[start..].join("\n") })
}

/// Reads lines from a pipe into the channel until it closes.
async fn pump(pipe: impl AsyncRead + Unpin, tx: mpsc::UnboundedSender<String>) {
    let mut lines = BufReader::new(pipe).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if tx.send(line).is_err() {
            break;
        }
    }
}

/// Kills the child's process group (the script and everything it started), then reaps the child.
async fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) =
        child.id().and_then(|id| i32::try_from(id).ok()).and_then(rustix::process::Pid::from_raw)
        && pid != rustix::process::Pid::INIT
        && pid != rustix::process::getpgrp()
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill().await;
}

/// `<bin> --version`, first line, best effort within 5 s. Cleared environment: the sandboxed `HOME` plus
/// the minimal base, nothing the server holds.
async fn version_of(bin: &Path, home: &Path) -> Option<String> {
    let mut command = Command::new(bin);
    command
        .arg("--version")
        .env_clear()
        .envs(crate::agent_env::minimal_os())
        .env("HOME", home)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let run = async {
        loop {
            match command.output().await {
                // A program written a moment ago can still be open for writing in a forked process.
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                other => return other,
            }
        }
    };
    let output = tokio::time::timeout(Duration::from_secs(5), run).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    (output.status.success() && !line.is_empty()).then(|| line.to_owned())
}

/// The last 20 lines of a tool's stderr, which is enough to explain a failure.
pub(crate) fn tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let start = lines.len().saturating_sub(20);
    lines[start..].join("\n")
}

/// Refuses an id that is not one plain path component.
fn check_plain(id: &str) -> Result<(), InstallError> {
    let mut parts = Path::new(id).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(InstallError::Unsupported("the agent id is not a plain name")),
    }
}

/// Refuses a `bin` that is absolute or climbs out of `HOME`.
fn check_relative(rel: &str) -> Result<(), InstallError> {
    let plain = !rel.is_empty() && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)));
    if plain { Ok(()) } else { Err(InstallError::Unsupported("`bin` is not a plain relative path")) }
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
