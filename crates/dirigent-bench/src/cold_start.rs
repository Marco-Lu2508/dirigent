//! Cold start and idle memory of the server binary, measured by running it as a child process.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use tokio::process::Command;

/// Token given to every benchmark server. It is a fixed bench-only value, never a real credential.
pub const BENCH_TOKEN: &str = "bench-token-not-a-secret";

/// How long a server may take to answer `/healthz` before the run counts as failed.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);

/// How to start the server: the executable and its arguments. Environment is set by the bench.
#[derive(Debug, Clone)]
pub struct ServerLaunch {
    /// Executable path.
    pub bin: PathBuf,
    /// Arguments before the environment is applied (empty for the real `dirigent` binary).
    pub args: Vec<String>,
}

/// Raw samples of the cold-start runs. Warm-up runs are not included.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColdStartSamples {
    /// Milliseconds from spawn to the first 200 from `/healthz`, one per run.
    pub cold_start_ms: Vec<f64>,
    /// `VmRSS` in MiB read `rss_wait` after spawn, one per run.
    pub rss_mb: Vec<f64>,
}

/// Runs the server `warmup + runs` times and keeps the samples of the last `runs`.
///
/// The first `warmup` runs warm the file cache and are discarded. `rss_wait` is the time after spawn at which the
/// resident set is read (two seconds for the budget).
///
/// # Errors
///
/// Fails if the server cannot be spawned, does not answer `/healthz` within ten seconds, or its `/proc` status
/// cannot be read.
pub async fn measure(
    launch: &ServerLaunch,
    warmup: usize,
    runs: usize,
    rss_wait: Duration,
) -> anyhow::Result<ColdStartSamples> {
    let mut samples = ColdStartSamples::default();
    for index in 0..warmup + runs {
        let (cold_ms, rss) = one_run(launch, rss_wait).await.with_context(|| format!("run {}", index + 1))?;
        if index >= warmup {
            samples.cold_start_ms.push(cold_ms);
            samples.rss_mb.push(rss);
        }
    }
    Ok(samples)
}

/// One run: spawn, poll `/healthz` every millisecond, read the RSS, stop the server.
async fn one_run(launch: &ServerLaunch, rss_wait: Duration) -> anyhow::Result<(f64, f64)> {
    let port = free_loopback_port()?;
    let dir = tempfile::tempdir().context("cannot create a data directory")?;
    let started = Instant::now();
    let mut child = Command::new(&launch.bin)
        .args(&launch.args)
        .env("DIRIGENT_LISTEN", format!("127.0.0.1:{port}"))
        .env("DIRIGENT_DATA_DIR", dir.path())
        .env("DIRIGENT_TOKEN", BENCH_TOKEN)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {}", launch.bin.display()))?;
    let pid = child.id().context("server exited before it could be measured")?;

    wait_for_health(port, started).await?;
    let cold_ms = started.elapsed().as_secs_f64() * 1000.0;

    tokio::time::sleep_until(tokio::time::Instant::from_std(started + rss_wait)).await;
    let rss = read_rss_mb(pid)?;

    child.kill().await.context("cannot stop the server")?;
    child.wait().await.context("cannot reap the server")?;
    Ok((cold_ms, rss))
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
}
