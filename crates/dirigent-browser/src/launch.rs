//! Chromium launch (P4 PB4). Starts the browser headless with an isolated profile and reads its `DevTools` URL from
//! stderr. The child gets a cleared environment and its own process group, which is killed when [`Launched`] drops.

use std::ffi::OsString;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, Command};

use crate::error::BrowserError;
use crate::profile;

/// Prefix of the stderr line Chromium prints once its `DevTools` endpoint is listening.
const DEVTOOLS_PREFIX: &str = "DevTools listening on ";
/// How long the launch waits for the `DevTools` line.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);
/// The only parent environment variables the child inherits.
const ENV_ALLOW: [&str; 4] = ["PATH", "HOME", "LANG", "TMPDIR"];

/// What the browser service needs to start Chromium.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserConfig {
    /// The Chromium executable.
    pub chromium: PathBuf,
    /// The Dirigent home. Profiles live under `<home>/browser/<profile>`.
    pub home: PathBuf,
    /// Allow-listed hosts with the addresses their DNS was checked against. Chromium maps each name to its address.
    pub resolved_hosts: Vec<(String, IpAddr)>,
}

/// A running Chromium. Dropping it kills its whole process group.
pub struct Launched {
    ws_url: String,
    /// Kept alive so `kill_on_drop` stops the group leader when this value drops.
    _child: Child,
    pid: u32,
}

impl Launched {
    /// The `DevTools` WebSocket URL, `ws://127.0.0.1:<port>/devtools/browser/<id>`.
    #[must_use]
    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }
}

impl Drop for Launched {
    fn drop(&mut self) {
        kill_group(self.pid);
        // `child` also has kill_on_drop set, so the group leader is killed even if the group kill fails.
    }
}

/// Starts Chromium for `profile` and waits for its `DevTools` URL.
///
/// # Errors
///
/// [`BrowserError::Launch`] for a bad profile name, a symlink in the profile path, a malformed host or a failed
/// [`BrowserError::ChromiumMissing`] when the executable does not exist; [`BrowserError::Timeout`] when no
/// `DevTools` line appears within 30 s.
pub async fn launch(cfg: &BrowserConfig, profile: &str) -> Result<Launched, BrowserError> {
    let dirs = profile::prepare(&cfg.home, profile)?;
    let rules = resolver_rules(&cfg.resolved_hosts)?;
    let no_sandbox = !user_namespaces_available();
    if no_sandbox {
        tracing::warn!("user namespaces are unavailable: starting Chromium with --no-sandbox");
    }

    let mut cmd = Command::new(&cfg.chromium);
    cmd.args(chromium_args(&dirs.data, &rules, no_sandbox))
        .env_clear()
        .envs(inherited_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);

    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => BrowserError::ChromiumMissing,
        _ => BrowserError::Launch(format!("cannot start Chromium: {e}")),
    })?;
    let pid = child.id().ok_or_else(|| BrowserError::Launch("Chromium has no process id".to_owned()))?;
    let stderr =
        child.stderr.take().ok_or_else(|| BrowserError::Launch("Chromium has no stderr".to_owned()))?;

    // From here on `launched` owns the child: any early return kills the process group.
    let mut launched = Launched { ws_url: String::new(), _child: child, pid };
    let mut lines = BufReader::new(stderr).lines();
    let url = match tokio::time::timeout(LAUNCH_TIMEOUT, read_devtools_url(&mut lines)).await {
        Ok(found) => found?,
        Err(_) => return Err(BrowserError::Timeout),
    };
    launched.ws_url = url;
    // Keep draining stderr so Chromium never blocks on a full pipe. The text is not logged: it may carry paths.
    tokio::spawn(async move { while matches!(lines.next_line().await, Ok(Some(_))) {} });
    Ok(launched)
}

/// Reads stderr lines until the `DevTools` line appears and returns its WebSocket URL.
async fn read_devtools_url<R: AsyncBufRead + Unpin>(lines: &mut Lines<R>) -> Result<String, BrowserError> {
    while let Some(line) =
        lines.next_line().await.map_err(|e| BrowserError::Launch(format!("reading Chromium output: {e}")))?
    {
        if let Some(rest) = line.strip_prefix(DEVTOOLS_PREFIX) {
            let url = rest.trim();
            return if url.starts_with("ws://") {
                Ok(url.to_owned())
            } else {
                Err(BrowserError::Launch("`DevTools` line carries no ws:// URL".to_owned()))
            };
        }
    }
    Err(BrowserError::Launch("Chromium exited before printing its `DevTools` URL".to_owned()))
}

/// The Chromium command line for one profile. `--no-sandbox` only when user namespaces are unavailable.
fn chromium_args(data: &Path, rules: &str, no_sandbox: bool) -> Vec<String> {
    let mut args = vec![
        "--headless=new".to_owned(),
        "--remote-debugging-port=0".to_owned(),
        format!("--user-data-dir={}", data.display()),
        "--disable-extensions".to_owned(),
        "--disable-background-networking".to_owned(),
        "--disable-gpu".to_owned(),
        "--disable-dev-shm-usage".to_owned(),
        "--no-first-run".to_owned(),
        format!("--host-resolver-rules={rules}"),
    ];
    if no_sandbox {
        args.push("--no-sandbox".to_owned());
    }
    args
}

/// Builds `--host-resolver-rules`: each allow-listed host maps to its checked address and every other name fails.
fn resolver_rules(hosts: &[(String, IpAddr)]) -> Result<String, BrowserError> {
    let mut rules = Vec::with_capacity(hosts.len() + 1);
    for (host, ip) in hosts {
        if !plain_host(host) {
            return Err(BrowserError::Launch(format!("host {host:?} is not a plain host name")));
        }
        rules.push(format!("MAP {host} {ip}"));
    }
    rules.push("MAP * ~NOTFOUND".to_owned());
    Ok(rules.join(","))
}

/// Lower-case letters, digits, `-` and `.` only, so a host can never inject a second rule or flag.
fn plain_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

/// The parent variables the child may inherit. Everything else, including every `DIRIGENT_*`, is dropped.
fn inherited_env() -> Vec<(&'static str, OsString)> {
    ENV_ALLOW.iter().filter_map(|key| std::env::var_os(key).map(|value| (*key, value))).collect()
}

/// False when the kernel, `AppArmor` or container seccomp forbids unprivileged user namespaces, the case that needs
/// `--no-sandbox`.
fn user_namespaces_available() -> bool {
    let status = fs::read_to_string("/proc/self/status").ok();
    user_namespaces_allowed(
        Path::new("/proc/self/ns/user").exists(),
        fs::read_to_string("/proc/sys/kernel/unprivileged_userns_clone").ok().as_deref(),
        fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").ok().as_deref(),
        status.as_deref(),
    )
}

/// Pure policy check for [`user_namespaces_available`].
fn user_namespaces_allowed(
    has_user_ns: bool,
    unprivileged_clone: Option<&str>,
    apparmor_restrict: Option<&str>,
    proc_status: Option<&str>,
) -> bool {
    if !has_user_ns {
        return false;
    }
    if unprivileged_clone.is_some_and(|v| v.trim() == "0")
        || apparmor_restrict.is_some_and(|v| v.trim() == "1")
    {
        return false;
    }
    if proc_status
        .is_some_and(|s| s.lines().any(|line| line.starts_with("Seccomp:") && line.trim_end().ends_with('2')))
    {
        return false;
    }
    true
}

/// Kills the process group led by `pid`. A group that already exited is not an error.
fn kill_group(pid: u32) {
    let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else {
        return;
    };
    if let Err(e) = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL) {
        tracing::debug!(error = %e, "kill of the Chromium process group failed");
    }
}

#[cfg(test)]
mod tests {
    use super::user_namespaces_allowed;

    #[test]
    fn user_namespaces_policy_checks_kernel_apparmor_and_seccomp() {
        assert!(user_namespaces_allowed(true, Some("1\n"), Some("0\n"), Some("Seccomp:\t0\n")));
        assert!(user_namespaces_allowed(true, None, None, Some("Seccomp:\t0\n")));
        assert!(!user_namespaces_allowed(false, Some("1\n"), None, None));
        assert!(!user_namespaces_allowed(true, Some("0\n"), None, None));
        assert!(!user_namespaces_allowed(true, Some("1\n"), Some("1\n"), Some("Seccomp:\t0\n")));
        assert!(!user_namespaces_allowed(true, Some("1\n"), Some("0\n"), Some("Seccomp:\t2\n")));
    }
}
