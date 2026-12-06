//! Supervision of one script run: reads the raw output of its terminal into the run's buffer, publishes each chunk and
//! ends the run once the child exited (after a bounded drain) or the terminal is gone.

use std::sync::Arc;
use std::time::Duration;

use dirigent_types::{
    GlobalEvent, ScriptRunEvent, ScriptRunId, ScriptRunStatus, SessionId, TerminalId, TerminalState,
};
use tokio::sync::broadcast;
use tokio::time::interval;

use super::output::Utf8Carry;
use super::runner::{Shared, lock, prune_ended};
use crate::sessions::now_ms;

/// How long output is still read after the child exited, for background processes that keep writing.
pub const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(500);
/// How often the supervisor asks the terminal service for the child's state.
const POLL: Duration = Duration::from_millis(50);

/// Runs until the child has exited (or the terminal is gone), drains its output for [`DRAIN_AFTER_EXIT`], then records
/// the status, publishes `Ended` and stores the exit code. The terminal is not closed here: the reaper collects it.
pub(super) async fn supervise(
    shared: Arc<Shared>,
    id: ScriptRunId,
    session: SessionId,
    terminal: TerminalId,
    mut output: broadcast::Receiver<Arc<[u8]>>,
) {
    let mut carry = Utf8Carry::default();
    let mut ticker = interval(POLL);
    let exit = loop {
        tokio::select! {
            read = output.recv() => match read {
                Ok(chunk) => append(&shared, &id, &carry.push(&chunk)),
                // A subscriber that fell behind misses the bytes in between; the run keeps going.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                // The actor is gone: the terminal was closed and no more output can come.
                Err(broadcast::error::RecvError::Closed) => break None,
            },
            _ = ticker.tick() => match shared.terminals.manager().info(&session, &terminal) {
                Ok(info) if info.state != TerminalState::Running => {
                    break Some(info.exit_code.unwrap_or(-1));
                }
                Ok(_) => {}
                // Removed from the manager: nothing is left to read.
                Err(_) => break None,
            },
        }
    };
    let code = match exit {
        Some(code) => {
            // Bounded: a background process that keeps the terminal busy must not hold the run open.
            let _ =
                tokio::time::timeout(DRAIN_AFTER_EXIT, drain(&shared, &id, &mut output, &mut carry)).await;
            code
        }
        None => -1,
    };
    append(&shared, &id, &carry.finish());
    finish(&shared, &id, code);
}

/// Reads and publishes output until the terminal closes. The caller bounds it with a timeout.
async fn drain(
    shared: &Shared,
    id: &ScriptRunId,
    output: &mut broadcast::Receiver<Arc<[u8]>>,
    carry: &mut Utf8Carry,
) {
    loop {
        match output.recv().await {
            Ok(chunk) => append(shared, id, &carry.push(&chunk)),
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Appends decoded text to the run's buffer and publishes it as one `Output` event.
fn append(shared: &Shared, id: &ScriptRunId, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut runs = lock(shared);
    if let Some(run) = runs.get_mut(id) {
        let offset = run.output.total();
        run.output.append(text);
        run.info.output_len = run.output.total();
        shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Output {
            run_id: id.clone(),
            offset,
            text: text.to_owned(),
        }));
    }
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
