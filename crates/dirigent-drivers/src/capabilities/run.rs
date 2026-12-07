//! Running one child process under the probe rules: deadline, stdout cap, whole-group kill, reaping.

use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use super::CapabilityError;
use super::text::clean_text;

/// Bytes of stderr kept; the rest is read and discarded so the child never blocks on a full pipe.
const STDERR_KEPT: usize = 64 * 1024;
/// Characters of stderr shown in [`CapabilityError::Failed`].
const STDERR_SHOWN: usize = 500;
/// How long reaping a killed child may take before giving up.
const REAP_WAIT: Duration = Duration::from_secs(5);

/// Starts the command; retries a few times on `ETXTBSY`, which a script written a moment ago can hit.
async fn spawn(command: &mut Command) -> Result<Child, CapabilityError> {
    let mut attempt = 0;
    loop {
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 5 => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(CapabilityError::NotFound(e.to_string()));
            }
            Err(e) => return Err(CapabilityError::Spawn(e.to_string())),
        }
    }
}

/// Reads up to `cap` bytes; the flag is true when the stream held more (reading stops there).
async fn read_capped(mut reader: impl AsyncRead + Unpin, cap: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut buf = vec![0u8; 8192];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => return (kept, false),
            Ok(n) => {
                let room = cap - kept.len();
                kept.extend_from_slice(&buf[..n.min(room)]);
                if n > room {
                    return (kept, true);
                }
            }
        }
    }
}

/// Reads to the end, keeping the first `cap` bytes.
async fn drain_head(mut reader: impl AsyncRead + Unpin, cap: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = vec![0u8; 8192];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => return kept,
            Ok(n) => kept.extend_from_slice(&buf[..n.min(cap.saturating_sub(kept.len()))]),
        }
    }
}

/// SIGKILLs every process of the group led by `pid`, then reaps the child so it leaves no zombie.
async fn kill_and_reap(child: &mut Child, pid: Option<u32>) {
    if let Some(group) = pid.and_then(|pid| i32::try_from(pid).ok()).and_then(Pid::from_raw) {
        let _ = kill_process_group(group, Signal::KILL);
    }
    let _ = child.start_kill();
    let _ = tokio::time::timeout(REAP_WAIT, child.wait()).await;
}

fn stderr_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let cleaned: Vec<String> = text.lines().take(50).map(clean_text).collect();
    cleaned.join("\n").chars().take(STDERR_SHOWN).collect()
}

/// Runs `command` (already configured with environment, group and pipes) and returns its stdout bytes.
///
/// `Timeout` and `OutputTooLarge` kill the whole process group and reap the child before they are returned; neither
/// carries any of the output.
pub(super) async fn run_command(
    mut command: Command,
    timeout: Duration,
    max_stdout: usize,
) -> Result<Vec<u8>, CapabilityError> {
    let mut child = spawn(&mut command).await?;
    let pid = child.id();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        kill_and_reap(&mut child, pid).await;
        return Err(CapabilityError::Spawn("no output pipes".into()));
    };
    let stderr_task = tokio::spawn(drain_head(stderr, STDERR_KEPT));
    let deadline = Instant::now() + timeout;
    let read = tokio::time::timeout_at(deadline, read_capped(stdout, max_stdout)).await;
    let Ok((bytes, too_large)) = read else {
        kill_and_reap(&mut child, pid).await;
        stderr_task.abort();
        return Err(CapabilityError::Timeout);
    };
    if too_large {
        kill_and_reap(&mut child, pid).await;
        stderr_task.abort();
        return Err(CapabilityError::OutputTooLarge);
    }
    let Ok(waited) = tokio::time::timeout_at(deadline, child.wait()).await else {
        kill_and_reap(&mut child, pid).await;
        stderr_task.abort();
        return Err(CapabilityError::Timeout);
    };
    let status = waited.map_err(|e| CapabilityError::Spawn(e.to_string()))?;
    if status.success() {
        stderr_task.abort();
        return Ok(bytes);
    }
    let stderr = tokio::time::timeout(Duration::from_millis(200), stderr_task).await;
    let stderr = stderr.ok().and_then(Result::ok).unwrap_or_default();
    Err(CapabilityError::Failed { code: status.code(), stderr: stderr_text(&stderr) })
}
