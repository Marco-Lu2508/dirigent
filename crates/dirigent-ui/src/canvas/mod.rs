//! The canvas board pane (P4 PB14, UIW1): a background that pans and zooms, one layer `div` with a single CSS `transform`, and
//! the items inside it. The math is in `camera`, `cull` and `item`, the choices in `pick` (both tested natively); this file
//! connects them to the DOM, the state and the server (`net`). Item text reaches the DOM only as text nodes: no `inner_html`.

pub mod camera;
pub mod cull;
// Hit testing and snapping are pure and tested; the board does not use them until the drag task wires them.
#[allow(dead_code)]
pub mod item;
pub mod layer;
pub mod net;
pub mod pick;
pub mod state;

use dirigent_protocol::api::AddItemRequest;
use dirigent_types::{BoardId, CanvasEvent, CanvasKind};
use leptos::prelude::*;
use leptos::task::spawn_local;

use self::camera::{Camera, clamp_scale};
use self::cull::{CULL_MARGIN, cull, viewport_world};
use self::item::rect_of;
use self::layer::CanvasLayer;
use self::pick::{DEFAULT_BOARD_NAME, next_position, note_text, pick_board};
use self::state::CanvasState;
use crate::app::Ctx;

/// Scale step of the zoom buttons.
const ZOOM_STEP: f64 = 1.25;

/// Width and height of a new note, in board units.
const NOTE_SIZE: (f64, f64) = (160.0, 64.0);

/// Shows the first board of the list (or the one already shown, when the list still holds it) with its items. An empty list
/// leaves the pane with no board; a failed call sets the error banner.
async fn load_board(ctx: Ctx) {
    let boards = match net::list_boards().await {
        Ok(boards) => boards,
        Err(message) => {
            ctx.error.set(Some(message.to_owned()));
            return;
        }
    };
    let current = ctx.state.with_untracked(|s| s.canvas.board.clone());
    let Some(board) = pick_board(&boards, current.as_ref()) else {
        ctx.state.update(|s| s.canvas = CanvasState::default());
        return;
    };
    match net::list_items(&board).await {
        Ok(items) => ctx.state.update(|s| s.canvas.show(board, items)),
        Err(message) => ctx.error.set(Some(message.to_owned())),
    }
}

/// The board shown, if any.
fn current_board(ctx: Ctx) -> Option<BoardId> {
    ctx.state.with_untracked(|s| s.canvas.board.clone())
}

/// The canvas pane. Loads the board list when mounted (the pane is mounted when its tab opens) and shows the board held in
/// `AppState::canvas`.
#[component]
pub fn CanvasPane(ctx: Ctx) -> impl IntoView {
    let viewport = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new((800.0_f64, 600.0_f64));
    let drag = RwSignal::new(None::<(f64, f64)>);
    let note = RwSignal::new(String::new());

    spawn_local(load_board(ctx));

    let camera = move || ctx.state.with(|s| s.canvas.camera);

    // The visible items: the culled indices of the board, recomputed when the board or the camera changes.
    let visible = move || {
        let cam = camera();
        let (w, h) = size.get();
        let Some(view) = viewport_world(cam.tx, cam.ty, cam.scale, w, h) else {
            return Vec::new();
        };
        ctx.state.with(|s| {
            let rects: Vec<_> = s.canvas.items.iter().map(rect_of).collect();
            cull(&rects, &view, CULL_MARGIN)
                .into_iter()
                .filter_map(|i| s.canvas.items.get(i).cloned())
                .collect()
        })
    };

    let pointer_down = move |ev: leptos::ev::PointerEvent| {
        if let Some(el) = viewport.get() {
            let rect = el.get_bounding_client_rect();
            size.set((rect.width(), rect.height()));
        }
        drag.set(Some((f64::from(ev.client_x()), f64::from(ev.client_y()))));
    };
    let pointer_move = move |ev: leptos::ev::PointerEvent| {
        if let Some((x, y)) = drag.get() {
            let (nx, ny) = (f64::from(ev.client_x()), f64::from(ev.client_y()));
            ctx.state.update(|s| s.canvas.camera = s.canvas.camera.pan(nx - x, ny - y));
            drag.set(Some((nx, ny)));
        }
    };
    let pointer_up = move |_: leptos::ev::PointerEvent| drag.set(None);

    // Zoom about the centre of the viewport, keeping the board point there fixed.
    let zoom = move |factor: f64| {
        let (w, h) = size.get_untracked();
        ctx.state.update(|s| {
            let next = clamp_scale(s.canvas.camera.scale * factor);
            s.canvas.camera = s.canvas.camera.zoom_at((w / 2.0, h / 2.0), next);
        });
    };

    let select = Callback::new(move |id: u64| ctx.state.update(|s| s.canvas.selected = Some(id)));

    let new_board = move |_| {
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match net::create_board(&csrf, DEFAULT_BOARD_NAME).await {
                Ok(board) => ctx.state.update(|s| s.canvas.show(board, Vec::new())),
                Err(message) => ctx.error.set(Some(message.to_owned())),
            }
        });
    };

    let add_note = move |_| {
        let Some(text) = note_text(&note.get_untracked()) else {
            ctx.error.set(Some("Note text must be 1 to 128 bytes".to_owned()));
            return;
        };
        let Some(board) = current_board(ctx) else {
            return;
        };
        let (count, z) = ctx.state.with_untracked(|s| {
            let z = s.canvas.items.iter().map(|i| i.z).max().map_or(0, |z| z.saturating_add(1));
            (s.canvas.items.len(), z)
        });
        let (x, y) = next_position(count);
        let request = AddItemRequest {
            kind: CanvasKind::Note,
            x,
            y,
            w: NOTE_SIZE.0,
            h: NOTE_SIZE.1,
            z,
            ref_id: text,
        };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match net::add_item(&csrf, &board, &request).await {
                Ok(item) => {
                    note.set(String::new());
                    // The server also publishes `Added`; `apply` ignores an id it already holds.
                    ctx.state.update(|s| {
                        if s.canvas.board.as_ref() == Some(&board) {
                            s.canvas.apply(&CanvasEvent::Added(item));
                        }
                    });
                }
                Err(message) => ctx.error.set(Some(message.to_owned())),
            }
        });
    };

    let delete_selected = move |_| {
        let Some(item) = ctx.state.with_untracked(|s| s.canvas.selected) else {
            return;
        };
        let Some(board) = current_board(ctx) else {
            return;
        };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match net::remove_item(&csrf, &board, item).await {
                Ok(()) => ctx.state.update(|s| {
                    if s.canvas.board.as_ref() == Some(&board) {
                        s.canvas.apply(&CanvasEvent::Removed { id: item });
                    }
                }),
                Err(message) => ctx.error.set(Some(message.to_owned())),
            }
        });
    };

    let has_board = move || ctx.state.with(|s| s.canvas.board.is_some());
    let has_selection = move || ctx.state.with(|s| s.canvas.selected.is_some());

    view! {
        <section class="canvas-pane" aria-label="Canvas board">
            <div class="canvas-toolbar">
                <button type="button" on:click=new_board>"New board"</button>
                <button type="button" on:click=move |_| zoom(ZOOM_STEP) aria-label="Zoom in">"+"</button>
                <button type="button" on:click=move |_| zoom(1.0 / ZOOM_STEP) aria-label="Zoom out">"−"</button>
                <button
                    type="button"
                    on:click=move |_| ctx.state.update(|s| s.canvas.camera = Camera::default())
                >
                    "Reset view"
                </button>
                <button type="button" on:click=delete_selected disabled=move || !has_selection()>
                    "Delete selected"
                </button>
            </div>
            <Show when=has_board fallback=|| view! { <p>"No board yet. Use New board to create one."</p> }>
                <div class="canvas-toolbar">
                    <input
                        type="text"
                        aria-label="Note text"
                        prop:value=move || note.get()
                        on:input=move |ev| note.set(event_target_value(&ev))
                    />
                    <button type="button" on:click=add_note>"Add note"</button>
                </div>
            </Show>
            <div
                class="canvas-viewport"
                node_ref=viewport
                on:pointerdown=pointer_down
                on:pointermove=pointer_move
                on:pointerup=pointer_up
                on:pointercancel=pointer_up
            >
                <CanvasLayer transform=move || camera().transform_css() items=visible select=select />
            </div>
        </section>
    }
}
