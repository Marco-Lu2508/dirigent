//! Supervision of one script run: reads its output, publishes it in chunks, applies the stop escalation and ends the run.

use std::future::pending;
use std::os::unix::process::ExitStatusExt;
use std::sync::Arc;
use std::time::Duration;

use dirigent_types::{GlobalEvent, ScriptRunEvent, ScriptRunId, ScriptRunStatus};
use rustix::process::Signal;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout};
use tokio::sync::Notify;
use tokio::time::{Instant, interval, sleep_until};

use super::output::Utf8Carry;
use super::runner::{Shared, lock, prune_ended, signal_group};
use crate::sessions::now_ms;

/// Output leaves the server at most this often.
pub const FLUSH_INTERVAL: Duration = Duration::from_millis(50);
/// Output leaves the server as soon as this many bytes wait.
pub const FLUSH_BYTES: usize = 16 * 1024;
/// Time between SIGTERM and SIGKILL when a run is stopped.
pub const STOP_GRACE: Duration = Duration::from_secs(3);
/// How long output is still read after the script exited, for background processes that keep the pipe open.
pub const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(500);

/// Exit code of a process: its status, or 128 plus the signal that ended it.
fn code_of(status: std::process::ExitStatus) -> i32 {
    status.code().or_else(|| status.signal().map(|sig| 128 + sig)).unwrap_or(-1)
}

/// Waits for an optional deadline; never completes when there is none.
async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => sleep_until(at).await,
        None => pending().await,
    }
}

/// Publishes the buffered text of a run as one `Output` event and keeps it in the run's buffer.
fn flush(shared: &Shared, id: &ScriptRunId, pending_text: &mut String) {
    if pending_text.is_empty() {
        return;
    }
    let text = std::mem::take(pending_text);
    let mut runs = lock(shared);
    if let Some(run) = runs.get_mut(id) {
        let offset = run.output.total();
        run.output.append(&text);
        run.info.output_len = run.output.total();
        shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Output {
            run_id: id.clone(),
            offset,
            text,
        }));
    }
}

/// Runs until the child has exited, its output is drained and no stop is still escalating. Then it records the
/// status, publishes `Ended` and stores the exit code.
pub(super) async fn supervise(
    mut child: Child,
    mut stdout: ChildStdout,
    shared: Arc<Shared>,
    id: ScriptRunId,
    stop: Arc<Notify>,
    pgid: Option<i32>,
) {
    let mut carry = Utf8Carry::default();
    let mut pending_text = String::new();
    let mut chunk = vec![0u8; 8192];
    let mut ticker = interval(FLUSH_INTERVAL);
    let mut stdout_open = true;
    let mut exit_code: Option<i32> = None;
    let mut kill_at: Option<Instant> = None;
    let mut drain_until: Option<Instant> = None;

    loop {
        if exit_code.is_some()
            && kill_at.is_none()
            && (!stdout_open || drain_until.is_some_and(|t| Instant::now() >= t))
        {
            break;
        }
        let timer = match (kill_at, drain_until) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        tokio::select! {
            read = stdout.read(&mut chunk), if stdout_open => match read {
                Ok(0) | Err(_) => {
                    stdout_open = false;
                    pending_text.push_str(&carry.finish());
                }
                Ok(n) => {
                    pending_text.push_str(&carry.push(&chunk[..n]));
                    if pending_text.len() >= FLUSH_BYTES {
                        flush(&shared, &id, &mut pending_text);
                    }
                }
            },
            _ = ticker.tick() => flush(&shared, &id, &mut pending_text),
            status = child.wait(), if exit_code.is_none() => {
                let code = status.map_or(-1, code_of);
                exit_code = Some(code);
                if kill_at.is_none() {
                    drain_until = Some(Instant::now() + DRAIN_AFTER_EXIT);
                }
            }
            () = stop.notified() => {
                signal_group(pgid, Signal::TERM);
                kill_at = Some(Instant::now() + STOP_GRACE);
            }
            () = until(timer), if timer.is_some() => {
                let now = Instant::now();
                if kill_at.is_some_and(|t| now >= t) {
                    signal_group(pgid, Signal::KILL);
                    kill_at = None;
                    drain_until = Some(now + DRAIN_AFTER_EXIT);
                }
            }
        }
    }

    flush(&shared, &id, &mut pending_text);
    finish(&shared, &id, exit_code.unwrap_or(-1));
    drop(child);
}

/// Sets the final state of a run, publishes `Ended`, records the exit code and prunes old runs of the project.
fn finish(shared: &Shared, id: &ScriptRunId, code: i32) {
    let ended_at = now_ms();
    let info = {
        let mut runs = lock(shared);
        let Some(run) = runs.get_mut(id) else {
            return;
        };
        run.info.status = if run.stop_requested {
            ScriptRunStatus::Stopped
        } else if code == 0 {
            ScriptRunStatus::Succeeded
        } else {
            ScriptRunStatus::Failed
        };
        run.info.ended_at_ms = Some(ended_at);
        run.info.exit_code = Some(code);
        let info = run.info.clone();
        prune_ended(&mut runs, &info.project_id);
        info
    };
    shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Ended(info.clone())));
    if let Err(err) = shared.store.record_script_run(&info.script_id, code, ended_at) {
        tracing::warn!(error = %err, "could not record script exit code");
    }
}
