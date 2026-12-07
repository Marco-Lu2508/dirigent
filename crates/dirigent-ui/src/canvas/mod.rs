//! The canvas board pane (P4 PB14): a background that pans and zooms, one layer `div` with a single CSS `transform`, and the
//! items inside it. The math is in `camera`, `cull` and `item` (tested natively); this file connects them to the DOM and
//! the state. Item text reaches the DOM only as text nodes: no `inner_html`.

pub mod camera;
pub mod cull;
// Hit testing and snapping are pure and tested; the board does not use them until the drag task wires them.
#[allow(dead_code)]
pub mod item;
pub mod layer;
// `CanvasState::show` is called once the board list loads; until then the pane shows an empty board.
#[allow(dead_code)]
pub mod state;

use leptos::prelude::*;

use self::camera::{Camera, clamp_scale};
use self::cull::{CULL_MARGIN, cull, viewport_world};
use self::item::rect_of;
use self::layer::CanvasLayer;
use crate::app::Ctx;

/// Scale step of the zoom buttons.
const ZOOM_STEP: f64 = 1.25;

/// The canvas pane. Shows the board held in `AppState::canvas`; the board list is not loaded by this pane yet.
#[component]
pub fn CanvasPane(ctx: Ctx) -> impl IntoView {
    let viewport = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new((800.0_f64, 600.0_f64));
    let drag = RwSignal::new(None::<(f64, f64)>);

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

    view! {
        <section class="canvas-pane" aria-label="Canvas board">
            <div class="canvas-toolbar">
                <button type="button" on:click=move |_| zoom(ZOOM_STEP) aria-label="Zoom in">"+"</button>
                <button type="button" on:click=move |_| zoom(1.0 / ZOOM_STEP) aria-label="Zoom out">"−"</button>
                <button
                    type="button"
                    on:click=move |_| ctx.state.update(|s| s.canvas.camera = Camera::default())
                >
                    "Reset view"
                </button>
            </div>
            <div
                class="canvas-viewport"
                node_ref=viewport
                on:pointerdown=pointer_down
                on:pointermove=pointer_move
                on:pointerup=pointer_up
                on:pointercancel=pointer_up
            >
                <CanvasLayer transform=move || camera().transform_css() items=visible />
            </div>
        </section>
    }
}
