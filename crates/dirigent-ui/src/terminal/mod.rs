//! The terminal panel: tab bar, the screen of the active terminal and the create action. The pure parts are in
//! `mirror.rs`, `grid.rs`, `stream.rs`, `state.rs` and `tabs.rs`; this file only renders them. Terminal text is shown as
//! text nodes; colours are palette values written as CSS, never copied from terminal bytes.

#![allow(dead_code)] // The wasm-only wiring and the create action are called from the browser build only.

pub mod extract;
pub mod grid;
pub mod input;
pub mod mirror;
pub mod state;
pub mod stream;
pub mod tabs;
#[cfg(test)]
mod tests;
pub mod wire;

use dirigent_protocol::api::TerminalCreate;
use dirigent_protocol::routes::TERM_CREATE;
use dirigent_types::{TerminalId, TerminalInfo};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post;
use crate::app::Ctx;
use grid::Run;
use stream::StreamEvent;

/// Inline style of one run: colours from the palette, attributes as CSS. Built only from fixed strings and numbers.
#[must_use]
pub fn run_style(run: &Run) -> String {
    let (fg, bg) = if run.inverse { (&run.bg, &run.fg) } else { (&run.fg, &run.bg) };
    let mut parts: Vec<String> = Vec::new();
    if let Some(fg) = fg {
        parts.push(format!("color: {fg};"));
    }
    if let Some(bg) = bg {
        parts.push(format!("background-color: {bg};"));
    }
    if run.bold {
        parts.push("font-weight: bold;".to_owned());
    }
    if run.italic {
        parts.push("font-style: italic;".to_owned());
    }
    if run.underline {
        parts.push("text-decoration: underline;".to_owned());
    }
    parts.concat()
}

/// Creates a terminal in the open session and makes it the active tab. The server answers with its metadata.
pub fn create_terminal(ctx: Ctx) {
    let Some(session) = ctx.state.with_untracked(|s| s.open.clone()) else {
        return;
    };
    let csrf = ctx.csrf.get_untracked();
    let body = TerminalCreate { session, project: None, cwd: None, shell: None, sandbox: false };
    spawn_local(async move {
        match post::<TerminalCreate, TerminalInfo>(TERM_CREATE, Some(&csrf), &body).await {
            Ok(info) => {
                let id: TerminalId = info.id.clone();
                let title = info.title.clone();
                ctx.state.update(|s| {
                    s.terminals.apply_event(&dirigent_types::TerminalEvent::Created(info));
                    s.terminals.tabs.add(id.clone(), title);
                });
                wire::feed(ctx, &id, StreamEvent::Start);
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Tab bar of the terminal panel: one button per terminal, the active one marked; a button creates a terminal.
#[component]
fn TabBar(ctx: Ctx) -> impl IntoView {
    let tabs = move || ctx.state.with(|s| s.terminals.tabs.items.clone());
    let active = move || ctx.state.with(|s| s.terminals.tabs.active.clone());
    view! {
        <nav class="terminal-tabs" aria-label="Terminals">
            {move || {
                let current = active();
                tabs()
                    .into_iter()
                    .map(|tab| {
                        let is_active = current.as_ref() == Some(&tab.id);
                        let id = tab.id.clone();
                        view! {
                            <button
                                type="button"
                                class="terminal-tab"
                                aria-current=if is_active { "page" } else { "false" }
                                on:click=move |_| ctx.state.update(|s| {
                                    s.terminals.tabs.activate(&id);
                                })
                            >
                                {tab.title}
                            </button>
                        }
                    })
                    .collect_view()
            }}
            <button type="button" class="terminal-tab terminal-new" on:click=move |_| create_terminal(ctx)>
                "New terminal"
            </button>
        </nav>
    }
}

/// The screen of the active terminal as rows of runs. Rows are text nodes; the cursor is not drawn yet (see the
/// deviations in the commit body).
#[component]
fn Screen(ctx: Ctx) -> impl IntoView {
    let rows = move || {
        ctx.state.with(|s| {
            let id = s.terminals.tabs.active.clone()?;
            let entry = s.terminals.entries.get(&id)?;
            Some(grid::grid_runs_overlay(&entry.mirror, None))
        })
    };
    view! {
        <div class="terminal-grid" role="region" aria-label="Terminal screen">
            {move || {
                rows().map(|rows| {
                    rows.into_iter()
                        .map(|runs| {
                            view! {
                                <div class="term-row">
                                    {runs
                                        .into_iter()
                                        .map(|run| {
                                            let style = run_style(&run);
                                            view! { <span style=style>{run.text}</span> }
                                        })
                                        .collect_view()}
                                </div>
                            }
                        })
                        .collect_view()
                })
            }}
        </div>
    }
}

/// The terminal panel: tab bar, then the screen of the active terminal.
#[component]
pub fn TerminalPanel(ctx: Ctx) -> impl IntoView {
    view! {
        <section class="terminal-panel" aria-label="Terminal">
            <h2>"Terminal"</h2>
            <TabBar ctx=ctx />
            <Screen ctx=ctx />
        </section>
    }
}
