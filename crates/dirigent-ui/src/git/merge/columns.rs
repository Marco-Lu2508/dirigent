//! The read-only columns, the gutter and the result textarea of the merge editor. Rows come from `panes::vm`, and the
//! column rows are windowed with `diff_vm::visible_rows`. File content is rendered as text nodes only.

use dirigent_types::merge::{ChunkChoice, ChunkKind};
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::panes::vm::{self, ColumnRow};
use super::scroll::Pane;
use super::state::MergeState;
use crate::git::diff_vm::{spacers, visible_rows};

/// Height of the visible part of one column, in pixels.
pub const VIEWPORT_PX: f64 = 600.0;

/// Runs `f` on the merge state when there is one.
pub fn with_state<T>(editor: RwSignal<Option<MergeState>>, f: impl FnOnce(&MergeState) -> T) -> Option<T> {
    editor.with(|e| e.as_ref().map(f))
}

/// Changes the merge state when there is one.
pub fn update_state(editor: RwSignal<Option<MergeState>>, f: impl FnOnce(&mut MergeState)) {
    editor.update(|e| {
        if let Some(s) = e.as_mut() {
            f(s);
        }
    });
}

/// CSS class suffix of a chunk kind.
#[must_use]
pub fn kind_slug(kind: ChunkKind) -> &'static str {
    match kind {
        ChunkKind::Stable => "stable",
        ChunkKind::OursOnly => "ours-only",
        ChunkKind::TheirsOnly => "theirs-only",
        ChunkKind::Both => "both",
        ChunkKind::Conflict => "conflict",
    }
}

/// Scroll position of the element that fired a scroll event.
fn scroll_top_of(ev: &leptos::ev::Event) -> f64 {
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
        .map_or(0.0, |el| f64::from(el.scroll_top()))
}

/// One rendered row: line number, kind label and text. The focused chunk's rows carry `aria-current`.
fn row_view(row: ColumnRow, focus: Option<usize>) -> impl IntoView {
    let current = focus == Some(row.chunk);
    let class = format!("merge-row kind-{}", kind_slug(row.kind));
    view! {
        <div class=class style="height:20px" aria-current=move || if current { "true" } else { "false" }>
            <span class="merge-ln">{row.line_no}</span>
            <span class="merge-kind">{vm::kind_label(row.kind)}</span>
            <span class="merge-text">{row.text}</span>
        </div>
    }
}

/// One read-only column. Only the rows in view are mounted; spacers keep the scroll height. A user scroll reports
/// `(pane, top)` to `on_scroll`, and a programmatic position from `scroll` is applied to the element.
#[component]
pub fn Column(
    editor: RwSignal<Option<MergeState>>,
    pane: Pane,
    label: &'static str,
    scroll: RwSignal<f64>,
    on_scroll: Callback<(Pane, f64)>,
) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        let top = scroll.get();
        let Some(el) = node.get() else {
            return;
        };
        if (f64::from(el.scroll_top()) - top).abs() > 0.5 {
            #[allow(clippy::cast_possible_truncation)]
            // a pixel offset of a text column, far below i32::MAX
            el.set_scroll_top(top.round() as i32);
        }
    });
    let window = move || {
        with_state(editor, |s| {
            let total = vm::column_len(s.model(), pane);
            let range = visible_rows(total, scroll.get(), VIEWPORT_PX);
            let (top, bottom) = spacers(total, &range);
            (top, bottom, vm::column_rows(s.model(), pane, range), s.focus())
        })
    };
    view! {
        <div
            class="merge-column"
            role="region"
            aria-label=label
            node_ref=node
            on:scroll=move |ev| on_scroll.run((pane, scroll_top_of(&ev)))
        >
            {move || {
                window().map(|(top, bottom, rows, focus)| {
                    view! {
                        <div style=format!("height:{top}px")></div>
                        {rows.into_iter().map(|row| row_view(row, focus)).collect_view()}
                        <div style=format!("height:{bottom}px")></div>
                    }
                })
            }}
        </div>
    }
}

/// The gutter: for every non-`Stable` chunk, its buttons. A button of the current choice has `aria-pressed="true"`.
#[component]
pub fn Gutter(editor: RwSignal<Option<MergeState>>, show_base: RwSignal<bool>) -> impl IntoView {
    let chunks = move || {
        with_state(editor, |s| {
            s.model()
                .chunks
                .iter()
                .enumerate()
                .filter(|(_, c)| c.kind != ChunkKind::Stable)
                .map(|(i, c)| (i, c.clone(), s.choices().get(i).cloned().unwrap_or(ChunkChoice::Auto)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    };
    view! {
        <div class="merge-gutter">
            {move || {
                let base = show_base.get();
                chunks()
                    .into_iter()
                    .map(|(index, chunk, current)| {
                        let buttons = vm::gutter_buttons(&chunk, base, &current);
                        view! {
                            <div class="merge-gutter-chunk" data-chunk=index>
                                {buttons
                                    .into_iter()
                                    .map(|b| {
                                        let choice = b.choice.clone();
                                        let pressed = b.pressed;
                                        view! {
                                            <button
                                                type="button"
                                                class="merge-gutter-btn"
                                                aria-pressed=move || if pressed { "true" } else { "false" }
                                                on:click=move |_| {
                                                    let choice = choice.clone();
                                                    update_state(editor, |s| {
                                                        let _ = s.choose(index, choice);
                                                    });
                                                }
                                            >
                                                {b.label}
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                    })
                    .collect_view()
            }}
        </div>
    }
}

/// The result: a plain textarea holding `result_text()`. Typing makes it a manual edit.
#[component]
pub fn ResultPane(editor: RwSignal<Option<MergeState>>) -> impl IntoView {
    view! {
        <textarea
            class="merge-result"
            aria-label="Merged result"
            spellcheck="false"
            wrap="off"
            prop:value=move || with_state(editor, |s| s.result_text().to_owned()).unwrap_or_default()
            on:input=move |ev| {
                let text = event_target_value(&ev);
                update_state(editor, |s| s.edit_result(text));
            }
        ></textarea>
    }
}
