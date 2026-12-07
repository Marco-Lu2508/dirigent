//! One pane of the layout host: a tab strip (drag, keyboard move, close), the pane's buttons and the panel body.
//! DOM glue; the decisions are the pure functions of `dock`, `state` and `tree`. Tab names are untrusted text and are
//! rendered as text nodes only.

use dirigent_types::{Axis, PanelId};
use leptos::prelude::*;

use super::dock::{KeyMove, drop_attr, keyboard_move};
use super::host::Hub;
use super::host_panels::panel_content;
use super::persist::edit;
use super::state::{panel_label, parse_panel};

/// A tab being dragged: where it came from and where the press started.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    /// The pane the tab leaves.
    pub from: PanelId,
    /// The tab's name.
    pub tab: String,
    /// Pointer position at the press.
    pub start: (f64, f64),
    /// Whether the pointer has moved far enough to count as a drag.
    pub moved: bool,
}

/// The text of a tab: the panel's label for a known tab name, else the name itself.
fn tab_label(tab: &str) -> String {
    parse_panel(tab).map_or_else(|| tab.to_owned(), |p| panel_label(p).to_owned())
}

/// The panel a tab shows: the panel of that name, else the pane's own panel.
#[must_use]
pub fn tab_panel(pane: PanelId, tab: &str) -> PanelId {
    parse_panel(tab).unwrap_or(pane)
}

/// The pane of `panel`: strip, buttons, body.
pub fn pane_view(hub: Hub, panel: PanelId) -> AnyView {
    let tabs = move || hub.host.with(|h| h.root_tabs(panel));
    // The body follows the active tab through a memo, so it is rebuilt only when the active tab changes, not whenever
    // the host state is touched.
    let active_memo = Memo::new(move |_| hub.host.with(|h| h.active_tab(panel)).unwrap_or_default());
    let active = move || active_memo.get();
    let body = move || panel_content(hub.ctx, tab_panel(panel, &active_memo.get()));
    view! {
        <section
            class="layout-pane"
            data-layout-pane=""
            data-panel=super::state::panel_name(panel)
            data-drop=move || drop_attr(hub.hover.get(), panel)
            aria-label=panel_label(panel)
        >
            <div class="layout-strip" data-layout-strip="" role="tablist" aria-label=panel_label(panel)>
                {move || {
                    let now = active();
                    let all = tabs();
                    let len = all.len();
                    all.into_iter()
                        .enumerate()
                        .map(|(index, tab)| tab_button(hub, panel, tab.clone(), (index, len), tab == now))
                        .collect_view()
                }}
                <span class="layout-pane-actions">
                    {split_button(hub, panel, Axis::Horizontal, "Split right")}
                    {split_button(hub, panel, Axis::Vertical, "Split below")}
                    <button
                        type="button"
                        class="layout-action"
                        aria-label="Close pane"
                        on:click=move |_| edit(hub.ctx, hub.host, |h| h.close_pane(panel))
                    >
                        "Close pane"
                    </button>
                </span>
            </div>
            <div class="layout-body">{body}</div>
        </section>
    }
    .into_any()
}

/// A button that splits the pane along `axis` and shows the next hidden panel in the new half.
fn split_button(hub: Hub, panel: PanelId, axis: Axis, label: &'static str) -> impl IntoView {
    view! {
        <button
            type="button"
            class="layout-action"
            disabled=move || hub.new_panel().is_none()
            on:click=move |_| {
                if let Some(new) = hub.new_panel() {
                    edit(hub.ctx, hub.host, |h| h.split(panel, axis, new));
                }
            }
        >
            {label}
        </button>
    }
}

/// One tab: a button that selects, starts a drag on press and moves with Alt+Arrow, and a close button.
fn tab_button(
    hub: Hub,
    panel: PanelId,
    tab: String,
    (index, len): (usize, usize),
    selected: bool,
) -> impl IntoView {
    let label = tab_label(&tab);
    let (for_press, for_key, for_click, for_close) = (tab.clone(), tab.clone(), tab.clone(), tab);
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        if !ev.alt_key() {
            return;
        }
        let root = hub.host.with_untracked(|h| h.root.clone());
        let Some(step) = keyboard_move(&root, panel, (index, len), &ev.key(), ev.shift_key()) else { return };
        ev.prevent_default();
        let name = for_key.clone();
        edit(hub.ctx, hub.host, move |h| match step {
            KeyMove::Reorder(to) => h.move_tab(panel, &name, panel, to),
            KeyMove::ToPane(pane) => h.move_tab(panel, &name, pane, usize::MAX),
        });
    };
    view! {
        <span class="layout-tab-wrap">
            <button
                type="button"
                role="tab"
                class="layout-tab"
                data-layout-tab=""
                aria-selected=if selected { "true" } else { "false" }
                on:pointerdown=move |ev| {
                    if ev.button() == 0 {
                        hub.drag
                            .set(
                                Some(Drag {
                                    from: panel,
                                    tab: for_press.clone(),
                                    start: (f64::from(ev.client_x()), f64::from(ev.client_y())),
                                    moved: false,
                                }),
                            );
                    }
                }
                on:click=move |_| hub.host.update(|h| h.select_tab(panel, &for_click))
                on:keydown=on_key
            >
                {label}
            </button>
            <button
                type="button"
                class="layout-tab-close"
                aria-label="Close tab"
                on:click=move |_| {
                    let name = for_close.clone();
                    edit(hub.ctx, hub.host, move |h| h.close_tab(panel, &name));
                }
            >
                "×"
            </button>
        </span>
    }
}
