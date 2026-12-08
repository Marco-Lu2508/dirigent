//! Cold start and idle memory of the server binary, measured by running it as a child process.
//!
//! The budgeted cold start is a normal restart: the data directory was initialised by an earlier start, so database
//! creation, migrations and hashing the access token are not included. The first start on an empty data directory is
//! measured separately as `server_first_start_ms` and is not budgeted.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use tokio::process::Command;

/// Token given to every benchmark server. It is a fixed bench-only value, never a real credential.
pub const BENCH_TOKEN: &str = "bench-token-not-a-secret";

/// How long a server may take to answer `/healthz` before the run counts as failed.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(30);

/// How to start the server: the executable and its arguments. Environment is set by the bench.
#[derive(Debug, Clone)]
pub struct ServerLaunch {
    /// Executable path.
    pub bin: PathBuf,
    /// Arguments before the environment is applied (empty for the real `dirigent` binary).
    pub args: Vec<String>,
    /// Whether the cross-agent history runs (`DIRIGENT_HISTORY`). The budgets hold with it on.
    pub history: bool,
}

/// Raw samples. Warm-up restarts are not included.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColdStartSamples {
    /// Milliseconds from spawn to the first 200 from `/healthz` on an initialised data directory, one per restart.
    pub restart_ms: Vec<f64>,
    /// `VmRSS` in MiB read `rss_wait` after spawn during a measured restart, one per restart.
    pub rss_mb: Vec<f64>,
    /// Milliseconds from spawn to the first 200 from `/healthz` on a new empty data directory, one per run.
    pub first_start_ms: Vec<f64>,
}

/// Measures restarts and first starts.
///
/// One data directory is initialised by a start that is not measured. Then `warmup + runs` restarts run against that
/// same directory; the first `warmup` are discarded. Finally `first_runs` starts each use a new empty directory.
///
/// # Errors
///
/// Fails if a server cannot be spawned, does not answer `/healthz` within thirty seconds, or its `/proc` status cannot be
/// read.
pub async fn measure(
    launch: &ServerLaunch,
    warmup: usize,
    runs: usize,
    first_runs: usize,
    rss_wait: Duration,
) -> anyhow::Result<ColdStartSamples> {
    let mut samples = ColdStartSamples::default();

    let initialised = tempfile::tempdir().context("cannot create a data directory")?;
    one_run(launch, initialised.path(), None).await.context("initialising start (not measured)")?;
    for index in 0..warmup + runs {
        let (ms, rss) = one_run(launch, initialised.path(), Some(rss_wait))
            .await
            .with_context(|| format!("restart {}", index + 1))?;
        if index >= warmup {
            samples.restart_ms.push(ms);
            samples.rss_mb.push(rss.unwrap_or(f64::NAN));
        }
    }

    for index in 0..first_runs {
        let empty = tempfile::tempdir().context("cannot create a data directory")?;
        let (ms, _) = one_run(launch, empty.path(), None)
            .await
            .with_context(|| format!("first start {}", index + 1))?;
        samples.first_start_ms.push(ms);
    }
    Ok(samples)
}

/// One start on `dir`: spawn, poll `/healthz` every millisecond, optionally read the RSS `rss_wait` after spawn, then
/// stop the server. Returns the milliseconds to the first 200 and the RSS when requested.
async fn one_run(
    launch: &ServerLaunch,
    dir: &Path,
    rss_wait: Option<Duration>,
) -> anyhow::Result<(f64, Option<f64>)> {
    let port = free_loopback_port()?;
    // An empty home, so history scans no real agent store and the numbers do not depend on this machine's data.
    let home = tempfile::tempdir().context("cannot create an empty home")?;
    let started = Instant::now();
    let mut child = Command::new(&launch.bin)
        .args(&launch.args)
        .env("HOME", home.path())
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("HERMES_HOME")
        .env_remove("OPENCODE_DB")
        .env_remove("PRIME_AGENT_CODING_AGENT_DIR")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env("DIRIGENT_HISTORY", if launch.history { "1" } else { "0" })
        .env("DIRIGENT_LISTEN", format!("127.0.0.1:{port}"))
        .env("DIRIGENT_DATA_DIR", dir)
        .env("DIRIGENT_TOKEN", BENCH_TOKEN)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {}", launch.bin.display()))?;
    let pid = child.id().context("server exited before it could be measured")?;

    wait_for_health(port, started).await?;
    let ms = started.elapsed().as_secs_f64() * 1000.0;

    let rss = match rss_wait {
        Some(wait) => {
            tokio::time::sleep_until(tokio::time::Instant::from_std(started + wait)).await;
            Some(read_rss_mb(pid)?)
        }
        None => None,
    };

    child.kill().await.context("cannot stop the server")?;
    child.wait().await.context("cannot reap the server")?;
    Ok((ms, rss))
}

/// Polls `GET /healthz` every millisecond until it answers 200, or fails after [`HEALTH_TIMEOUT`].
async fn wait_for_health(port: u16, started: Instant) -> anyhow::Result<()> {
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{port}/healthz");
    loop {
        if started.elapsed() > HEALTH_TIMEOUT {
            bail!("server did not answer {url} within {HEALTH_TIMEOUT:?}");
        }
        if let Ok(resp) = client.get(&url).send().await
            && resp.status() == reqwest::StatusCode::OK
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// A loopback port that was free a moment ago. Binding and dropping the listener is the only way to pick one.
fn free_loopback_port() -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").context("cannot bind a loopback port")?;
    let port = listener.local_addr().context("no local address")?.port();
    Ok(port)
}

/// Resident set size of `pid` in MiB, from the `VmRSS` line of `/proc/<pid>/status` (kB, 1024 per MiB).
pub fn read_rss_mb(pid: u32) -> anyhow::Result<f64> {
    let path = format!("/proc/{pid}/status");
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {path}"))?;
    parse_vmrss_mb(&text).with_context(|| format!("no VmRSS in {path}"))
}

/// Parses the `VmRSS:` line of a `/proc/<pid>/status` file into MiB.
#[must_use]
pub fn parse_vmrss_mb(status: &str) -> Option<f64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    #[allow(clippy::cast_precision_loss, reason = "RSS is a few megabytes; the f64 mantissa is far larger")]
    Some(kb as f64 / 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vmrss_is_parsed_from_kib_to_mib() {
        let status = "Name:\tdirigent\nVmPeak:\t 900 kB\nVmRSS:\t   2048 kB\nThreads:\t4\n";
        assert_eq!(parse_vmrss_mb(status), Some(2.0));
    }

    #[test]
    fn missing_or_malformed_vmrss_is_none() {
        assert_eq!(parse_vmrss_mb("Name:\tx\n"), None);
        assert_eq!(parse_vmrss_mb("VmRSS:\tlots kB\n"), None);
    }

    #[test]
    fn restart_samples_exclude_the_initialising_start() {
        let samples =
            ColdStartSamples { restart_ms: vec![1.0], rss_mb: vec![2.0], first_start_ms: vec![3.0] };
        assert_eq!(samples.restart_ms.len(), 1);
        assert_eq!(samples.first_start_ms.len(), 1);
    }
}
