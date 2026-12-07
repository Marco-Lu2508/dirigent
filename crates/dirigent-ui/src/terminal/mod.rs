//! The terminal panel: tab bar, the screen of the active terminal and the create action. The pure parts are in
//! `mirror.rs`, `grid.rs`, `stream.rs`, `state.rs` and `tabs.rs`; this file only renders them. Terminal text is shown as
//! text nodes; colours are palette values written as CSS, never copied from terminal bytes.

#![allow(dead_code)] // The wasm-only wiring and the create action are called from the browser build only.

pub mod body;
pub mod commands;
pub mod extract;
pub mod geometry;
pub mod grid;
pub mod input;
pub mod keys;
pub mod mirror;
pub mod net;
pub mod observe;
mod pane;
pub mod pointer;
pub mod queue;
pub mod resize;
pub mod script;
pub mod state;
pub mod stream;
pub mod tabs;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_script;
#[cfg(test)]
mod tests_wiring;
pub mod wire;

use dirigent_protocol::api::TerminalCreate;
use dirigent_protocol::routes::TERM_CREATE;
use dirigent_types::{TerminalId, TerminalInfo};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post;
use crate::app::Ctx;
use grid::{Run, Selection};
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

/// Tab bar of the terminal panel: one button per terminal with its close button, the active one marked, and a button
/// that creates a terminal.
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
                        let script = !tab.kind.writable();
                        let is_active = current.as_ref() == Some(&tab.id);
                        let id = tab.id.clone();
                        let close_id = tab.id.clone();
                        let close_label = if script {
                            format!("Hide {}", tab.title)
                        } else {
                            format!("Close {}", tab.title)
                        };
                        view! {
                            <span class="terminal-tab-wrap">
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
                                <button
                                    type="button"
                                    class="terminal-tab-close"
                                    aria-label=close_label
                                    on:click=move |_| net::close_terminal(ctx, close_id.clone())
                                >
                                    "\u{d7}"
                                </button>
                            </span>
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

/// The attach row: "Attach to next prompt" sends the selected range to `TERM_EXTRACT`; "Remove attachment" clears the
/// pending attachment of the session. A status line tells what happened (also paste cuts and dropped input).
#[component]
fn AttachBar(ctx: Ctx, selection: RwSignal<Option<Selection>>, notice: RwSignal<String>) -> impl IntoView {
    let attached = RwSignal::new(false);
    // A script terminal cannot be extracted from (the server answers 404): the button stays disabled there.
    let can_attach_memo = Memo::new(move |_| ctx.state.with(|s| s.terminals.tabs.active_writable()));
    let can_attach = move || can_attach_memo.get();
    let has_selection = move || can_attach() && selection.with(Option::is_some);
    view! {
        <div class="terminal-actions">
            <button
                type="button"
                class="terminal-attach"
                prop:disabled=move || !has_selection()
                on:click=move |_| {
                    let id = ctx.state.with_untracked(|s| s.terminals.tabs.active.clone());
                    let sel = selection.get_untracked();
                    if let (Some(id), Some(sel)) = (id, sel) {
                        net::attach_selection(ctx, id, &sel, notice, attached);
                    }
                }
            >
                "Attach to next prompt"
            </button>
            <Show when=move || attached.get()>
                <button
                    type="button"
                    class="terminal-attach-clear"
                    on:click=move |_| {
                        let session = ctx.state.with_untracked(|s| {
                            let id = s.terminals.tabs.active.clone()?;
                            s.terminals.entries.get(&id)?.info.as_ref().map(|info| info.session.clone())
                        });
                        if let Some(session) = session {
                            net::clear_attachment(ctx, session, notice, attached);
                        }
                    }
                >
                    "Remove attachment"
                </button>
            </Show>
            <p class="terminal-notice" role="status">{move || notice.get()}</p>
        </div>
    }
}

/// The terminal panel: tab bar, attach row, then the viewport of the active terminal.
#[component]
pub fn TerminalPanel(ctx: Ctx) -> impl IntoView {
    let selection = RwSignal::new(None::<Selection>);
    let notice = RwSignal::new(String::new());
    view! {
        <section class="terminal-panel" aria-label="Terminal">
            <h2>"Terminal"</h2>
            <TabBar ctx=ctx />
            <AttachBar ctx=ctx selection=selection notice=notice />
            <pane::Viewport ctx=ctx selection=selection notice=notice />
        </section>
    }
}
