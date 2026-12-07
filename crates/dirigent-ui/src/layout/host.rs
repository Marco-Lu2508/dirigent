//! The layout host: renders the `LayoutNode` tree recursively and mounts the panels in the panes. The pure state is
//! in `state.rs`, the persistence in `persist.rs`; this file and its two neighbours are DOM glue (compiled by wasm
//! clippy, not executed: there is no browser on the build host).
//!
//! Panels are rebuilt only when the tree's shape changes (`skeleton`), not on a ratio drag or a tab edit.

use dirigent_i18n::{Direction, Locale};
use dirigent_types::{Axis, LayoutNode, PanelId};
use leptos::ev::{keydown, pointermove, pointerup};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::bus;
use super::dock::{DropTarget, Rect, drop_target, is_drag};
use super::host_pane::{Drag, pane_view};
use super::persist::{edit, persist};
use super::split::{key_for_axis, key_step, percent, ratio_from_pointer};
use super::state::{HostState, hidden_panels, parse_panel, ratio_at, skeleton};
use super::tree::Side;
use crate::app::Ctx;

/// Handles every pane shares. Copying it copies handles, not data.
#[derive(Clone, Copy)]
pub struct Hub {
    /// The app context (settings, CSRF token, error banner).
    pub ctx: Ctx,
    /// The tree and its save bookkeeping.
    pub host: RwSignal<HostState>,
    /// A tab being dragged.
    pub drag: RwSignal<Option<Drag>>,
    /// Where the dragged tab would land now.
    pub hover: RwSignal<Option<DropTarget>>,
    /// The panel the pane buttons split with.
    pub chosen: RwSignal<Option<PanelId>>,
    locale: Option<RwSignal<Locale>>,
}

impl Hub {
    /// Whether the document reads right to left (the locale decides, never a constant).
    #[must_use]
    pub fn rtl(&self) -> bool {
        self.locale.is_some_and(|l| l.get_untracked().direction() == Direction::Rtl)
    }

    /// The panel a new pane shows: the chosen one if still hidden, else the first hidden panel.
    #[must_use]
    pub fn new_panel(&self) -> Option<PanelId> {
        let hidden = self.host.with(|h| hidden_panels(&h.root));
        self.chosen.get().filter(|p| hidden.contains(p)).or_else(|| hidden.first().copied())
    }
}

/// The layout view: a toolbar, then the dock tree. Reached through the "Layout" tab of the navigation bar.
#[component]
pub fn LayoutHost(ctx: Ctx) -> impl IntoView {
    let stored = ctx.state.with_untracked(|s| s.settings.layout.clone());
    let hub = Hub {
        ctx,
        host: RwSignal::new(HostState::new(&stored)),
        drag: RwSignal::new(None),
        hover: RwSignal::new(None),
        chosen: RwSignal::new(None),
        locale: use_context::<RwSignal<Locale>>(),
    };
    // The screen follows the stored layout (a reload, another tab) unless a save is in flight.
    //
    // The stored layout goes through a memo: the effect used to read the whole app state, so it ran on every state
    // change (each terminal frame) and `update` notified every subscriber even when nothing changed. That rebuilt the
    // panel bodies, so a terminal's input textarea was replaced after each keystroke and lost the focus (found in a
    // real browser run). Now it runs only when the stored layout itself changes.
    let stored_layout = Memo::new(move |_| ctx.state.with(|s| s.settings.layout.clone()));
    Effect::new(move |_| {
        let layout = stored_layout.get();
        hub.host.update(|h| h.sync(&layout));
    });
    // The palette reaches the host through the bus while this view is mounted.
    let active = bus::active();
    active.set(true);
    on_cleanup(move || active.set(false));
    let pending = bus::command();
    Effect::new(move |_| {
        if let Some(cmd) = pending.get() {
            pending.set(None);
            edit(ctx, hub.host, |h| h.command(cmd));
        }
    });
    install_drag_listeners(hub);
    let shape = Memo::new(move |_| hub.host.with(|h| skeleton(&h.root)));
    view! {
        <section class="layout-host" aria-label="Layout">
            {toolbar(hub)}
            <div class="layout-root">{move || render_node(hub, shape.get(), Vec::new())}</div>
        </section>
    }
}

/// The toolbar: pick a hidden panel, add it as a pane, reset to the default.
fn toolbar(hub: Hub) -> impl IntoView {
    let hidden = move || hub.host.with(|h| hidden_panels(&h.root));
    view! {
        <div class="layout-toolbar">
            <label for="layout-new-panel">"New pane"</label>
            <select
                id="layout-new-panel"
                prop:value=move || hub.new_panel().map_or_else(String::new, |p| super::state::panel_name(p).to_owned())
                on:change=move |ev| hub.chosen.set(parse_panel(&event_target_value(&ev)))
            >
                {move || {
                    hidden()
                        .into_iter()
                        .map(|p| view! { <option value=super::state::panel_name(p)>{super::state::panel_label(p)}</option> })
                        .collect_view()
                }}
            </select>
            <button
                type="button"
                disabled=move || hub.new_panel().is_none()
                on:click=move |_| {
                    if let Some(p) = hub.new_panel() {
                        edit(hub.ctx, hub.host, |h| h.open_panel(p));
                    }
                }
            >
                "Add pane"
            </button>
            <button
                type="button"
                on:click=move |_| edit(hub.ctx, hub.host, |h| h.command(super::state::LayoutCommand::Reset))
            >
                "Reset layout"
            </button>
        </div>
    }
}

/// Renders one node; `path` is where it sits in the tree (for the splitter's ratio).
fn render_node(hub: Hub, node: LayoutNode, path: Vec<Side>) -> AnyView {
    match node {
        LayoutNode::Pane { panel, .. } => pane_view(hub, panel),
        LayoutNode::Split { axis, a, b, .. } => {
            let ratio = {
                let path = path.clone();
                move || hub.host.with(|h| ratio_at(&h.root, &path)).unwrap_or(0.5)
            };
            let container = NodeRef::<leptos::html::Div>::new();
            let class = match axis {
                Axis::Horizontal => "layout-split layout-split-row",
                Axis::Vertical => "layout-split layout-split-column",
            };
            let (mut first, mut second) = (path.clone(), path.clone());
            first.push(Side::A);
            second.push(Side::B);
            view! {
                <div class=class node_ref=container style=move || format!("--ratio: {}", ratio())>
                    <div class="layout-child layout-first">{render_node(hub, *a, first)}</div>
                    {separator(hub, axis, path, container)}
                    <div class="layout-child layout-second">{render_node(hub, *b, second)}</div>
                </div>
            }
            .into_any()
        }
    }
}

/// The splitter between two children: pointer drag (local while dragging, saved on release) and arrow keys.
fn separator(hub: Hub, axis: Axis, path: Vec<Side>, container: NodeRef<leptos::html::Div>) -> impl IntoView {
    let dragging = RwSignal::new(false);
    let now = {
        let path = path.clone();
        Signal::derive(move || hub.host.with(|h| ratio_at(&h.root, &path)).unwrap_or(0.5))
    };
    let orientation = match axis {
        Axis::Horizontal => "vertical",
        Axis::Vertical => "horizontal",
    };
    let on_move = {
        let path = path.clone();
        move |ev: leptos::ev::PointerEvent| {
            if !dragging.get_untracked() {
                return;
            }
            let Some(el) = container.get_untracked() else { return };
            let rect = el.get_bounding_client_rect();
            let (pos, start, size, reversed) = match axis {
                Axis::Horizontal => (f64::from(ev.client_x()), rect.x(), rect.width(), hub.rtl()),
                Axis::Vertical => (f64::from(ev.client_y()), rect.y(), rect.height(), false),
            };
            if let Some(ratio) = ratio_from_pointer(pos, start, size, reversed) {
                // Local only: the server hears about it on release.
                hub.host.update(|h| {
                    let _ = h.set_ratio(&path, ratio);
                });
            }
        }
    };
    let on_end = move |ev: leptos::ev::PointerEvent| {
        if dragging.get_untracked() {
            dragging.set(false);
            if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                let _ = el.release_pointer_capture(ev.pointer_id());
            }
            persist(hub.ctx, hub.host);
        }
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let mut key = ev.key();
        if axis == Axis::Horizontal && hub.rtl() {
            key = match key.as_str() {
                "ArrowLeft" => "ArrowRight".to_owned(),
                "ArrowRight" => "ArrowLeft".to_owned(),
                _ => key,
            };
        }
        if key_for_axis(axis, &key)
            && let Some(next) = key_step(now.get_untracked(), &key, ev.shift_key())
        {
            ev.prevent_default();
            let path = path.clone();
            edit(hub.ctx, hub.host, move |h| h.set_ratio(&path, next));
        }
    };
    view! {
        <div
            class="layout-splitter"
            role="separator"
            tabindex="0"
            aria-label="Resize panes"
            aria-orientation=orientation
            aria-valuemin="10"
            aria-valuemax="90"
            aria-valuenow=move || percent(now.get()).to_string()
            on:pointerdown=move |ev| {
                ev.prevent_default();
                if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                    let _ = el.set_pointer_capture(ev.pointer_id());
                }
                dragging.set(true);
            }
            on:pointermove=on_move
            on:pointerup=on_end
            on:pointercancel=on_end
            on:keydown=on_key
        ></div>
    }
}

/// Window listeners for a tab drag: movement finds the drop target, release applies it, Escape cancels.
///
/// The listeners live on the window, which outlives this view: they are removed when the view goes away. Without that,
/// the next key press after leaving the Layout tab ran a handler over signals that were already disposed, and the page
/// ended in a `reactive value has already been disposed` panic (found in the first real browser run).
fn install_drag_listeners(hub: Hub) {
    let moves = window_event_listener(pointermove, move |ev| {
        let Some(drag) = hub.drag.get_untracked() else { return };
        let (x, y) = (f64::from(ev.client_x()), f64::from(ev.client_y()));
        let moved = drag.moved || is_drag(x - drag.start.0, y - drag.start.1);
        if moved != drag.moved {
            hub.drag.update(|d| {
                if let Some(d) = d {
                    d.moved = true;
                }
            });
        }
        if moved {
            hub.hover.set(find_target((x, y), hub.rtl()));
        }
    });
    let ups = window_event_listener(pointerup, move |_| {
        let drag = hub.drag.get_untracked();
        let target = hub.hover.get_untracked();
        hub.drag.set(None);
        hub.hover.set(None);
        if let (Some(drag), Some(target)) = (drag, target)
            && drag.moved
        {
            edit(hub.ctx, hub.host, move |h| h.drop_tab(drag.from, &drag.tab, target));
        }
    });
    let keys = window_event_listener(keydown, move |ev| {
        if ev.key() == "Escape" && hub.drag.get_untracked().is_some() {
            hub.drag.set(None);
            hub.hover.set(None);
        }
    });
    on_cleanup(move || {
        moves.remove();
        ups.remove();
        keys.remove();
    });
}

/// The drop target under the pointer, read from the panes' rectangles in the document.
fn find_target(point: (f64, f64), rtl: bool) -> Option<DropTarget> {
    let nodes = document().query_selector_all("[data-layout-pane]").ok()?;
    for i in 0..nodes.length() {
        let Some(el) = nodes.get(i).and_then(|n| n.dyn_into::<web_sys::Element>().ok()) else { continue };
        let Some(panel) = el.get_attribute("data-panel").as_deref().and_then(parse_panel) else { continue };
        let r = el.get_bounding_client_rect();
        let rect = Rect { x: r.x(), y: r.y(), w: r.width(), h: r.height() };
        let strip_h = el
            .query_selector("[data-layout-strip]")
            .ok()
            .flatten()
            .map_or(0.0, |s| s.get_bounding_client_rect().height());
        let mids: Vec<f64> = match el.query_selector_all("[data-layout-tab]") {
            Ok(tabs) => (0..tabs.length())
                .filter_map(|j| tabs.get(j).and_then(|n| n.dyn_into::<web_sys::Element>().ok()))
                .map(|t| {
                    let b = t.get_bounding_client_rect();
                    b.x() + b.width() / 2.0
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        if let Some(target) = drop_target(panel, rect, strip_h, &mids, point, rtl) {
            return Some(target);
        }
    }
    None
}
