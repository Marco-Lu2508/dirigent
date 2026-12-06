//! Leptos component of the editor: the windowed, keyed rows and the hidden textarea for input and IME.
//!
//! Browser glue only. The decisions are in `viewport` and `input`, which are tested natively. The DOM tests of
//! this component (`tests/editor_view.rs`) are compiled for wasm and run in the ED29 browser harness.

use dirigent_editor::buffer::Buffer;
use dirigent_editor::edit::{self, EditCommand};
use dirigent_editor::lines::Position;
use leptos::html;
use leptos::prelude::*;

use super::input::{ImeEvent, ImeState, diff_to_command, gated_apply, ime_step};
use super::viewport::{LINE_HEIGHT_PX, OVERSCAN_ROWS, VIEWPORT_PX, row_keys, visible_range};

/// Editor with windowed rows. `text` is the initial content; `read_only` ignores every input event.
#[component]
#[allow(clippy::needless_pass_by_value)] // Leptos component props are owned values.
pub fn EditorView(#[prop(into)] text: String, #[prop(optional)] read_only: bool) -> impl IntoView {
    // `text` is read once to build the buffer; the signal owns the content afterwards.
    let buffer = RwSignal::new(Buffer::from_text(text.as_str()));
    let scroll_top = RwSignal::new(0.0_f64);
    // Insertion point of the next typed text, as a buffer position.
    let caret = RwSignal::new(Position { line: 0, col: 0 });
    // Text the hidden textarea held at the last event. It is cleared after every commit, so it only holds
    // uncommitted input.
    let shadow = RwSignal::new(String::new());
    let ime = RwSignal::new(ImeState::Idle);
    let viewport_ref = NodeRef::<html::Div>::new();
    let input_ref = NodeRef::<html::Textarea>::new();

    // Lines to mount. Recomputed on scroll and on a change of the line count only.
    let range = Memo::new(move |_| {
        let total = buffer.with(Buffer::len_lines);
        visible_range(total, scroll_top.get(), VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS)
    });
    let content_style = move || {
        let height = f64::from(buffer.with(Buffer::len_lines)) * LINE_HEIGHT_PX;
        format!("position:relative;height:{height}px")
    };

    // Single write path: read-only is checked here, and the caret follows an applied insert.
    let apply = move |cmd: EditCommand| {
        buffer.update(|b| {
            if let (Ok(Some(_)), EditCommand::Insert { at, text }) =
                (gated_apply(b, cmd.clone(), read_only), &cmd)
            {
                caret.set(edit::end_of(*at, text));
            }
        });
    };

    let on_scroll = move |_| {
        if let Some(div) = viewport_ref.get_untracked() {
            scroll_top.set(f64::from(div.scroll_top()));
        }
    };

    // Input outside a composition: the textarea diff becomes one command; the textarea is then emptied.
    let on_input = move |_| {
        if ime.get_untracked() == ImeState::Composing {
            return;
        }
        let Some(ta) = input_ref.get_untracked() else { return };
        let value = ta.value();
        if let Some(cmd) = diff_to_command(&shadow.get_untracked(), &value, caret.get_untracked()) {
            apply(cmd);
        }
        ta.set_value("");
        shadow.set(String::new());
    };

    let on_composition_start = move |_| {
        let (next, _) = ime_step(ime.get_untracked(), ImeEvent::Start);
        ime.set(next);
    };

    // The composed text is committed once, here, as a single Insert.
    let on_composition_end = move |_| {
        let Some(ta) = input_ref.get_untracked() else { return };
        let value = ta.value();
        let (next, commit) = ime_step(ime.get_untracked(), ImeEvent::End(&value));
        ime.set(next);
        ta.set_value("");
        shadow.set(String::new());
        if let Some(text) = commit {
            apply(EditCommand::Insert { at: caret.get_untracked(), text });
        }
    };

    view! {
        <div
            class="ed-viewport"
            node_ref=viewport_ref
            style=format!("position:relative;overflow:auto;height:{VIEWPORT_PX}px")
            on:scroll=on_scroll
        >
            <div class="ed-content" style=content_style>
                <For
                    each=move || row_keys(range.get())
                    key=|line| *line
                    children=move |line: u32| {
                        // Memo: a row re-renders only when its own text changes.
                        let line_text = Memo::new(move |_| buffer.with(|b| b.line(line).unwrap_or_default()));
                        let top = f64::from(line) * LINE_HEIGHT_PX;
                        view! {
                            <div
                                class="ed-row"
                                data-line=line
                                style=format!(
                                    "position:absolute;left:0;right:0;height:{LINE_HEIGHT_PX}px;top:{top}px"
                                )
                            >
                                {move || line_text.get()}
                            </div>
                        }
                    }
                />
            </div>
            <textarea
                class="ed-input"
                aria-label="Editor input"
                node_ref=input_ref
                style="position:absolute;opacity:0;width:1px;height:1px;left:0;top:0"
                on:input=on_input
                on:compositionstart=on_composition_start
                on:compositionend=on_composition_end
            ></textarea>
        </div>
    }
}
