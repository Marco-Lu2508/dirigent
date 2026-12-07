//! Measuring the terminal viewport and watching it for size changes. The numbers go through the pure helpers of
//! `geometry.rs` and `resize.rs`; the browser calls here only read rectangles and run the timer. Not executed in a
//! browser (no browser on the build host): the pure parts have native tests, this file compiles under wasm32 clippy.

use std::time::Duration;

use dirigent_types::{TermSize, TerminalId};
use leptos::html;
use leptos::prelude::*;

use super::geometry::{cell_from_pixel, fit_size};
use super::net::send_resize;
use super::resize::{QUIET_MS, ResizeDebounce};
use crate::app::Ctx;

/// Characters in the measuring probe; its width divided by this is the width of one cell.
pub const PROBE_CHARS: f64 = 10.0;

/// Size in pixels of one cell, measured on the hidden probe of the viewport.
fn cell_size(probe: NodeRef<html::Span>) -> Option<(f64, f64)> {
    let rect = probe.get()?.get_bounding_client_rect();
    Some((rect.width() / PROBE_CHARS, rect.height()))
}

/// The grid size that fits the viewport now.
fn fitting_size(viewport: NodeRef<html::Div>, probe: NodeRef<html::Span>) -> Option<TermSize> {
    let element = viewport.get()?;
    let (cell_w, cell_h) = cell_size(probe)?;
    fit_size(f64::from(element.client_width()), f64::from(element.client_height()), cell_w, cell_h)
}

/// The cell under a pointer position given in viewport coordinates of the page (`client_x`, `client_y`), for the
/// terminal `id`. `None` when the viewport is not measured yet or the terminal is unknown.
#[must_use]
pub fn cell_at(
    ctx: Ctx,
    id: &TerminalId,
    viewport: NodeRef<html::Div>,
    probe: NodeRef<html::Span>,
    client: (i32, i32),
) -> Option<(usize, usize)> {
    let origin = viewport.get()?.get_bounding_client_rect();
    let (cell_w, cell_h) = cell_size(probe)?;
    let (cols, rows) =
        ctx.state.with_untracked(|s| s.terminals.entries.get(id).map(|e| (e.mirror.cols, e.mirror.rows)))?;
    let x = f64::from(client.0) - origin.left();
    let y = f64::from(client.1) - origin.top();
    cell_from_pixel(x, y, cell_w * f64::from(cols), cell_h * f64::from(rows), cols, rows)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Milliseconds since 1970 are positive.
fn now_ms() -> u64 {
    web_sys::js_sys::Date::now() as u64
}

/// Records the size that fits now and, after the quiet period, sends it when it differs from the terminal's own size.
/// Called by the observer on every size change and when the active tab changes.
pub fn schedule_resize(
    ctx: Ctx,
    debounce: StoredValue<ResizeDebounce>,
    viewport: NodeRef<html::Div>,
    probe: NodeRef<html::Span>,
) {
    // A script terminal is read-only: the client does not resize it (the server would answer 404).
    if !ctx.state.with_untracked(|s| s.terminals.tabs.active_writable()) {
        return;
    }
    let Some(size) = fitting_size(viewport, probe) else {
        return;
    };
    debounce.update_value(|d| d.observe(size, now_ms()));
    set_timeout(
        move || {
            let Some(id) = ctx.state.with_untracked(|s| s.terminals.tabs.active.clone()) else {
                return;
            };
            let current = ctx.state.with_untracked(|s| {
                s.terminals.entries.get(&id).map(|e| TermSize { cols: e.mirror.cols, rows: e.mirror.rows })
            });
            let Some(current) = current else {
                return;
            };
            if let Some(due) = debounce.try_update_value(|d| d.poll(now_ms(), current)).flatten() {
                send_resize(ctx, id, due);
            }
        },
        Duration::from_millis(QUIET_MS + 20),
    );
}

/// Keeps the browser observer and its callback alive for the life of the panel.
#[cfg(target_arch = "wasm32")]
type Holder = Option<(web_sys::ResizeObserver, wasm_bindgen::closure::Closure<dyn FnMut()>)>;

/// Starts a `ResizeObserver` on the viewport once it is mounted; it disconnects when the panel goes away.
#[cfg(target_arch = "wasm32")]
pub fn observe(
    ctx: Ctx,
    debounce: StoredValue<ResizeDebounce>,
    viewport: NodeRef<html::Div>,
    probe: NodeRef<html::Span>,
) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let holder: StoredValue<Holder, LocalStorage> = StoredValue::new_local(None);
    viewport.on_load(move |element| {
        let callback = Closure::<dyn FnMut()>::new(move || schedule_resize(ctx, debounce, viewport, probe));
        let Ok(observer) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()) else {
            return;
        };
        observer.observe(&element);
        holder.set_value(Some((observer, callback)));
    });
    on_cleanup(move || {
        let taken = holder.try_update_value(Option::take).flatten();
        if let Some((observer, _)) = taken {
            observer.disconnect();
        }
    });
}

/// Native builds have no browser to observe.
#[cfg(not(target_arch = "wasm32"))]
pub fn observe(
    _ctx: Ctx,
    _debounce: StoredValue<ResizeDebounce>,
    _viewport: NodeRef<html::Div>,
    _probe: NodeRef<html::Span>,
) {
}
