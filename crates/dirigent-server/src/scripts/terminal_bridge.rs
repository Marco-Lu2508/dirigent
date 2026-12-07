//! Script runs on the terminal service (P2 TERM13, decision D7).
//!
//! # Design
//!
//! - States of a run: `Running` from `start` until its terminal reports that the child exited or that the terminal
//!   closed. Then `Stopped` when a stop was requested, `Succeeded` for exit code 0, and `Failed` otherwise. A run whose
//!   terminal cannot be created is recorded at once as `Failed`, without a terminal.
//! - Who owns the terminal: the server. The terminal is created under the reserved chat session [`script_session`]
//!   (`script-<project id>`) and registered with the owner marker [`SCRIPT_OWNER`]. A paired client may READ it (the
//!   stream and the snapshot, `TerminalService::lookup_read`) so the run shows in a terminal tab, but it cannot write,
//!   resize, close, extract from or list it: those answer 404, as for a foreign terminal. Only the script routes act
//!   on it, through this module.
//! - Command, cwd and env: the command is the argument of `/bin/sh -c` (or of `docker exec` for a sandboxed project),
//!   never a shell string built here. The cwd is the project root through the terminal manager's cwd guard; the
//!   environment goes through its scrubbing, as for every terminal (TERM2). A sandboxed run starts only when the route
//!   passes the container name.
//! - Output: every PTY read is also sent on the terminal's raw tap (`create_tapped` in `dirigent-term`). The supervisor
//!   in [`super::pump`] decodes the tap into the run's [`super::output::OutputBuffer`], and the output route serves that
//!   buffer, so byte offsets keep their meaning. A PTY merges stderr into stdout and turns `\n` into `\r\n`, so the
//!   offsets count those bytes. The run view reads frames from the terminal stream instead.
//! - Stop: SIGTERM goes to the process group at once. After [`STOP_GRACE`] the terminal is closed, which sends SIGHUP and
//!   then SIGKILL to the group. A run that ends after a stop request is `Stopped`, whatever its exit code.
//! - Exit code: the terminal's exit code (a signal gives 128 plus the signal number). It is `-1` when the terminal was
//!   already removed by a close.
//! - Restart: none. A new start creates a new terminal and a new run id.
//! - Unchanged: the run history of each project (`KEEP_ENDED`), the exit code stored with the script, the stop button,
//!   and the output of finished runs, which stays in memory until the run is pruned.
//! - The terminal id is on the wire `ScriptRun` (`terminal_id`), set from the start. A terminal is closed 3 s after a
//!   stop request and collected by the reaper after the idle grace, so the id can outlive its terminal: the stream and
//!   snapshot then answer 404.
//! - Deviation from the plan text, kept on purpose: the `Output` events come from the raw tap, not from the frames.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dirigent_term::manager::CreateRequest;

use dirigent_types::{ProjectId, ProjectInfo, ProjectScript, SessionId, TerminalId};
use rustix::process::Signal;
use tokio::sync::broadcast;

use crate::error::HttpError;
use crate::terminals::{TerminalService, map_err, script_command, spawn_forwarder};

/// Time between SIGTERM and closing the terminal when a run is stopped.
pub const STOP_GRACE: Duration = Duration::from_secs(3);

/// The reserved chat session of the terminals of the script runs of `project`.
#[must_use]
pub fn script_session(project: &ProjectId) -> SessionId {
    SessionId::new(format!("script-{}", project.as_str()))
}

/// A started script terminal: its id and the receiver of its raw output, made before the child ran.
pub struct ScriptTerminal {
    /// The terminal of the run.
    pub id: TerminalId,
    /// Raw PTY output chunks, in order.
    pub output: broadcast::Receiver<Arc<[u8]>>,
}

/// Creates the terminal of one script run, registers it with the server owner and starts its lifecycle forwarder.
///
/// `container` is the sandbox container of the project when its sandbox is on; `None` runs the script on the host.
///
/// # Errors
/// The terminal errors mapped as for every terminal (`map_err`).
pub fn start_script_terminal(
    terminals: &Arc<TerminalService>,
    project: &ProjectInfo,
    script: &ProjectScript,
    container: Option<&str>,
) -> Result<ScriptTerminal, HttpError> {
    let (program, args) = script_command(container, &script.command);
    let session = script_session(&project.id);
    let req = CreateRequest {
        session: session.clone(),
        project: Some(project.id.clone()),
        root: PathBuf::from(&project.path),
        cwd_rel: PathBuf::from("."),
        program,
        args,
        sandbox: container.is_some(),
        title: script.name.clone(),
        size: None,
    };
    let extra_env = [
        ("DIRIGENT_PROJECT_PATH".to_owned(), project.path.clone()),
        ("DIRIGENT_PROJECT_NAME".to_owned(), project.name.clone()),
    ];
    let (info, output) = terminals.manager().create_tapped(req, &extra_env).map_err(map_err)?;
    terminals.register_script(info.id.clone(), session.clone());
    spawn_forwarder(terminals, session, &info.id);
    Ok(ScriptTerminal { id: info.id, output })
}

/// Sends SIGTERM to the process group of a run now, and closes its terminal after [`STOP_GRACE`] unless the terminal
/// is already gone. The close sends SIGHUP and then SIGKILL, so a process that ignores SIGTERM still ends.
pub fn escalate_stop(terminals: &Arc<TerminalService>, session: SessionId, terminal: TerminalId) {
    // A terminal that is already gone answers NotFound; there is nothing left to stop then.
    let _ = terminals.manager().send_signal(&session, &terminal, Signal::TERM);
    let svc = Arc::clone(terminals);
    tokio::spawn(async move {
        tokio::time::sleep(STOP_GRACE).await;
        let _ = svc.manager().close(&session, &terminal).await;
    });
}

#[cfg(test)]
mod tests {
    use super::script_session;
    use dirigent_types::ProjectId;

    #[test]
    fn script_session_is_reserved_per_project() {
        let project = ProjectId::new("p1");
        assert_eq!(script_session(&project).as_str(), "script-p1");
        assert_ne!(script_session(&project), script_session(&ProjectId::new("p2")));
    }

    #[test]
    fn owner_marker_is_not_a_digest() {
        // Client owners store the SHA-256 hex digest of their cookie: 64 lowercase hex characters.
        let marker = dirigent_server_owner_marker();
        let looks_like_digest = marker.len() == 64 && marker.bytes().all(|b| b.is_ascii_hexdigit());
        assert!(!looks_like_digest);
    }

    fn dirigent_server_owner_marker() -> &'static str {
        crate::terminals::SCRIPT_OWNER
    }
}
