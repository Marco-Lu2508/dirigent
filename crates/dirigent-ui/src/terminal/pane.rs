//! The screen of the active terminal with its DOM listeners: keys, paste, copy, IME composition, mouse selection and the
//! resize observer. Every decision is made by a pure helper (`keys.rs`, `input.rs`, `pointer.rs`, `geometry.rs`,
//! `queue.rs`, `resize.rs`); this file reads events and calls them. A script tab (`TabKind::Script`) gets no input
//! element and no key or paste listener: it shows output and allows selecting and copying only. It is not executed in a browser (no browser on the
//! build host) and compiles under the wasm32 clippy run only. Terminal text reaches the screen only as text nodes
//! through `grid_runs_overlay`; nothing here sets inner HTML.

use dirigent_types::TerminalId;
use leptos::html;
use leptos::prelude::*;
use web_sys::{ClipboardEvent, CompositionEvent, KeyboardEvent, PointerEvent};

use super::grid::{Selection, grid_runs_overlay};
use super::input::{Composition, ImeEvent, ime_reduce};
use super::keys::{DomKey, PASTE_CUT_NOTICE, committed_bytes, copy_text, dom_key_bytes, is_copy_chord};
use super::keys::{modes_of, paste_for_terminal};
use super::net::{Queues, send_bytes};
use super::observe::{cell_at, observe, schedule_resize};
use super::pointer::SelectionDrag;
use super::resize::ResizeDebounce;
use super::run_style;
use crate::app::Ctx;

/// The active terminal, if any.
fn active_id(ctx: Ctx) -> Option<TerminalId> {
    ctx.state.with_untracked(|s| s.terminals.tabs.active.clone())
}

/// Puts the selected text on the clipboard. Returns whether there was something to copy.
fn copy_selection(ctx: Ctx, selection: RwSignal<Option<Selection>>) -> bool {
    let Some(id) = active_id(ctx) else {
        return false;
    };
    let text = ctx.state.with_untracked(|s| {
        let entry = s.terminals.entries.get(&id)?;
        selection.with_untracked(|sel| copy_text(&entry.mirror, sel.as_ref()))
    });
    let Some(text) = text else {
        return false;
    };
    if let Some(window) = web_sys::window() {
        // A refused copy leaves the clipboard as it was, so the promise is not awaited.
        let _ = window.navigator().clipboard().write_text(&text);
    }
    true
}

/// The viewport: a measuring probe, a hidden text area that takes the focus (keys, paste and IME composition need an
/// editable target), and the grid of the active terminal.
#[component]
#[allow(clippy::too_many_lines)] // One component owns all the listeners that share the viewport's signals.
pub fn Viewport(ctx: Ctx, selection: RwSignal<Option<Selection>>, notice: RwSignal<String>) -> impl IntoView {
    let viewport = NodeRef::<html::Div>::new();
    let probe = NodeRef::<html::Span>::new();
    let ime = NodeRef::<html::Textarea>::new();
    let queues = StoredValue::new(Queues::new());
    let composition = StoredValue::new(Composition::default());
    let drag = StoredValue::new(SelectionDrag::default());
    let debounce = StoredValue::new(ResizeDebounce::default());
    let active = Memo::new(move |_| ctx.state.with(|s| s.terminals.tabs.active.clone()));

    observe(ctx, debounce, viewport, probe);
    // A new active terminal starts with no selection and gets the size of the viewport.
    Effect::new(move |_| {
        let _ = active.get();
        selection.set(None);
        schedule_resize(ctx, debounce, viewport, probe);
    });

    let send = move |bytes: Vec<u8>| {
        if let Some(id) = active_id(ctx) {
            send_bytes(ctx, queues, notice, &id, bytes);
        }
    };
    let compose = move |event: ImeEvent| composition.try_update_value(|c| ime_reduce(c, event)).flatten();
    let composing = move || composition.try_with_value(|c| c.composing).unwrap_or(false);
    let clear_ime = move || {
        if let Some(area) = ime.get_untracked() {
            area.set_value("");
        }
    };

    let on_keydown = move |ev: KeyboardEvent| {
        let name = ev.key();
        if is_copy_chord(&name, ev.ctrl_key(), ev.shift_key()) {
            if copy_selection(ctx, selection) {
                ev.prevent_default();
            }
            return;
        }
        let Some(id) = active_id(ctx) else {
            return;
        };
        let modes = ctx
            .state
            .with_untracked(|s| s.terminals.entries.get(&id).map(|e| modes_of(&e.mirror)))
            .unwrap_or_default();
        let key = DomKey {
            name: &name,
            ctrl: ev.ctrl_key(),
            alt: ev.alt_key(),
            shift: ev.shift_key(),
            meta: ev.meta_key(),
            composing: ev.is_composing() || composing(),
            altgr: ev.get_modifier_state("AltGraph"),
        };
        if let Some(bytes) = dom_key_bytes(&key, modes) {
            ev.prevent_default();
            send(bytes);
        }
    };
    let on_paste = move |ev: ClipboardEvent| {
        ev.prevent_default();
        let Some(id) = active_id(ctx) else {
            return;
        };
        let text = ev.clipboard_data().and_then(|data| data.get_data("text").ok()).unwrap_or_default();
        let bracketed = ctx
            .state
            .with_untracked(|s| s.terminals.entries.get(&id).map(|e| modes_of(&e.mirror).bracketed_paste))
            .unwrap_or(false);
        let paste = paste_for_terminal(&text, bracketed);
        if paste.truncated {
            notice.set(PASTE_CUT_NOTICE.to_owned());
        }
        send(paste.bytes);
    };
    let on_copy = move |ev: ClipboardEvent| {
        if copy_selection(ctx, selection) {
            ev.prevent_default();
        }
    };
    // Text that arrives without a handled key press (a virtual keyboard reports `Unidentified` keys) is typed text.
    let on_input = move |_: web_sys::Event| {
        if composing() {
            return;
        }
        if let Some(area) = ime.get_untracked() {
            let text = area.value();
            if !text.is_empty() {
                send(committed_bytes(&text));
            }
            area.set_value("");
        }
    };

    // The tab of a script run is read-only: no textarea, no key, paste or composition listeners.
    // A memo, not a closure over the state: `<Show>` re-renders its children whenever its condition is re-evaluated to
    // a changed value, and a plain closure re-ran on every state change (each terminal frame). That rebuilt the
    // textarea after the first typed character and the focus fell back to <body> (found in a real browser run).
    let writable_memo = Memo::new(move |_| ctx.state.with(|s| s.terminals.tabs.active_writable()));
    let writable = move || writable_memo.get();
    let on_pointerdown = move |ev: PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        ev.prevent_default();
        if let Some(area) = ime.get_untracked() {
            let _ = area.focus();
        } else if let Some(element) = viewport.get_untracked() {
            // A script tab has no input element: the viewport itself takes the focus so that copy works.
            let _ = element.focus();
        }
        let Some(id) = active_id(ctx) else {
            return;
        };
        if let Some(cell) = cell_at(ctx, &id, viewport, probe, (ev.client_x(), ev.client_y())) {
            if let Some(element) = viewport.get_untracked() {
                let _ = element.set_pointer_capture(ev.pointer_id());
            }
            let change = drag.try_update_value(|d| d.down(cell));
            if let Some(change) = change {
                selection.update(|current| change.apply(current));
            }
        }
    };
    let on_pointermove = move |ev: PointerEvent| {
        if !drag.try_with_value(SelectionDrag::active).unwrap_or(false) {
            return;
        }
        let Some(id) = active_id(ctx) else {
            return;
        };
        if let Some(cell) = cell_at(ctx, &id, viewport, probe, (ev.client_x(), ev.client_y()))
            && let Some(change) = drag.try_update_value(|d| d.drag(cell))
        {
            selection.update(|current| change.apply(current));
        }
    };
    let on_pointerend = move |ev: PointerEvent| {
        drag.update_value(SelectionDrag::up);
        if let Some(element) = viewport.get_untracked() {
            let _ = element.release_pointer_capture(ev.pointer_id());
        }
    };

    view! {
        <div
            class="terminal-viewport"
            role="group"
            aria-label="Terminal screen"
            node_ref=viewport
            tabindex="0"
            on:copy=on_copy
            on:pointerdown=on_pointerdown
            on:pointermove=on_pointermove
            on:pointerup=on_pointerend
            on:pointercancel=on_pointerend
        >
            <span class="terminal-probe" node_ref=probe aria-hidden="true">
                "0000000000"
            </span>
            <Show when=writable>
                <textarea
                    class="terminal-ime"
                    node_ref=ime
                    aria-label="Terminal input"
                    autocapitalize="off"
                    autocomplete="off"
                    spellcheck="false"
                    on:keydown=on_keydown
                    on:paste=on_paste
                    on:input=on_input
                    on:compositionstart=move |_: CompositionEvent| {
                        compose(ImeEvent::Start);
                    }
                    on:compositionupdate=move |ev: CompositionEvent| {
                        compose(ImeEvent::Update(ev.data().unwrap_or_default()));
                    }
                    on:compositionend=move |ev: CompositionEvent| {
                        if let Some(text) = compose(ImeEvent::End(ev.data().unwrap_or_default())) {
                            send(committed_bytes(&text));
                        }
                        clear_ime();
                    }
                ></textarea>
            </Show>
            <Grid ctx=ctx selection=selection />
        </div>
    }
}

/// The rows of the active terminal as runs of text nodes, with the cursor and the selection drawn by the overlay.
#[component]
fn Grid(ctx: Ctx, selection: RwSignal<Option<Selection>>) -> impl IntoView {
    let rows = move || {
        ctx.state.with(|s| {
            let id = s.terminals.tabs.active.clone()?;
            let entry = s.terminals.entries.get(&id)?;
            Some(selection.with(|sel| grid_runs_overlay(&entry.mirror, sel.as_ref())))
        })
    };
    view! {
        <div class="terminal-grid">
            {move || {
                rows()
                    .map(|rows| {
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
