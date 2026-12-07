//! The four terminal palette commands. The decision is pure ([`plan`]); [`run`] applies it to the app.

use dirigent_types::TerminalId;
use leptos::prelude::*;

use super::tabs::Tabs;
use crate::app::Ctx;

/// A terminal command of the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermCommand {
    /// Start a new terminal.
    New,
    /// Close the active terminal.
    Close,
    /// Activate the next tab.
    Next,
    /// Activate the previous tab.
    Prev,
}

/// What a command comes to once the tab state is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermPlan {
    /// Create a terminal in the open session.
    Create,
    /// Close this terminal (server first, then the tab).
    Close(TerminalId),
    /// The active tab changed.
    Activated,
    /// A terminal needs an open chat session.
    NoSession,
    /// There is no terminal tab to act on.
    NoTerminal,
}

/// Decides a command. `Next` and `Prev` change `tabs` here; the other two only name what the glue must do.
pub fn plan(command: TermCommand, tabs: &mut Tabs, has_session: bool) -> TermPlan {
    match command {
        TermCommand::New if has_session => TermPlan::Create,
        TermCommand::New => TermPlan::NoSession,
        TermCommand::Close => tabs.active.clone().map_or(TermPlan::NoTerminal, TermPlan::Close),
        TermCommand::Next if tabs.next() => TermPlan::Activated,
        TermCommand::Prev if tabs.prev() => TermPlan::Activated,
        TermCommand::Next | TermCommand::Prev => TermPlan::NoTerminal,
    }
}

/// The status line of a plan.
#[must_use]
pub fn message(plan: &TermPlan) -> &'static str {
    match plan {
        TermPlan::Create => "Starting a terminal",
        TermPlan::Close(_) => "Closing the terminal",
        TermPlan::Activated => "Terminal tab changed",
        TermPlan::NoSession => "Open a chat session to start a terminal",
        TermPlan::NoTerminal => "There is no terminal tab",
    }
}

/// Runs a command against the app and returns the status line for the palette.
pub fn run(ctx: Ctx, command: TermCommand) -> &'static str {
    let has_session = ctx.state.with_untracked(|s| s.open.is_some());
    let planned = ctx.state.try_update(|s| plan(command, &mut s.terminals.tabs, has_session));
    let Some(planned) = planned else {
        return message(&TermPlan::NoTerminal);
    };
    match &planned {
        TermPlan::Create => super::create_terminal(ctx),
        TermPlan::Close(id) => super::net::close_terminal(ctx, id.clone()),
        TermPlan::Activated | TermPlan::NoSession | TermPlan::NoTerminal => {}
    }
    message(&planned)
}
