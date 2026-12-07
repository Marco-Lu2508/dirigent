//! Script runs in terminal tabs: the run list opens the terminal of a run as a read-only tab. The server lets any
//! paired client read a script terminal (stream and snapshot) but not write to it, so these tabs are `TabKind::Script`.
//! The pure part is [`TerminalsState::open_script`] and [`run_terminal`]; [`open_run`] only starts the stream.

use dirigent_types::{ScriptRun, TerminalId};
use leptos::prelude::*;

use super::stream::StreamEvent;
use super::wire;
use crate::app::Ctx;

/// The terminal of a run, when the run has one (a run whose terminal could not be created has none).
#[must_use]
pub fn run_terminal(run: &ScriptRun) -> Option<&TerminalId> {
    run.terminal_id.as_ref()
}

/// Opens the terminal of `run` in a read-only tab titled with the script name and starts its stream. Returns `false`
/// when the run has no terminal.
pub fn open_run(ctx: Ctx, run: &ScriptRun) -> bool {
    let Some(id) = run_terminal(run).cloned() else {
        return false;
    };
    let title = run.name.clone();
    let fresh = ctx.state.try_update(|s| s.terminals.open_script(id.clone(), title)).unwrap_or(false);
    if fresh {
        wire::feed(ctx, &id, StreamEvent::Start);
    }
    true
}
