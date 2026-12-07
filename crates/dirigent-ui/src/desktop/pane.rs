//! The computer-use pane (P5 PFM2): the status message, the start and stop controls, the canvas that shows the newest
//! frame, and the pointer and key events that become `DesktopInput`. The canvas exists only while the pane is live and
//! a desktop runs. Browser glue: compiles for wasm32, not executed here. The coordinates are scaled by `scale_point`.

use dirigent_protocol::api::{DesktopInput, DesktopStartRequest, DesktopStatus};
use dirigent_protocol::routes;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::frame::{draw, scale_point};
use super::{PaneState, load_status, pane_state};
use crate::api::{post, post_empty};
use crate::app::Ctx;

/// Size of the virtual screen the start control asks for.
const START_SIZE: (u32, u32) = (1280, 720);

/// Starts the desktop; the answer is the new status, or the error message shown in the banner.
fn start_desktop(ctx: Ctx) {
    let csrf = ctx.csrf.get_untracked();
    let body = DesktopStartRequest { width: START_SIZE.0, height: START_SIZE.1 };
    spawn_local(async move {
        match post::<_, DesktopStatus>(routes::DESKTOP_START, Some(csrf.as_str()), &body).await {
            Ok(status) => ctx.state.update(|s| s.desktop.status = Some(status)),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Stops the desktop and resets the frame state.
fn stop_desktop(ctx: Ctx) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match post_empty(routes::DESKTOP_STOP, Some(csrf.as_str()), &serde_json::json!({})).await {
            Ok(()) => ctx.state.update(|s| {
                s.desktop.frame = None;
                s.desktop.last_seq = 0;
                if let Some(status) = s.desktop.status.as_mut() {
                    status.running = false;
                    status.width = 0;
                    status.height = 0;
                }
            }),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Sends one input event. A refused event (rate limit, unsupported build) is dropped silently: the next move or key
/// replaces it.
fn send_input(ctx: Ctx, input: DesktopInput) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let _ = post_empty(routes::DESKTOP_INPUT, Some(csrf.as_str()), &input).await;
    });
}

/// The frame position of a pointer event on the canvas, or `None` when no frame is shown.
fn frame_point(
    ctx: Ctx,
    canvas: &web_sys::HtmlCanvasElement,
    ev: &web_sys::MouseEvent,
) -> Option<(u32, u32)> {
    let frame = ctx.state.with_untracked(|s| s.desktop.frame.as_ref().map(|f| (f.width, f.height)))?;
    let offset = (f64::from(ev.offset_x()), f64::from(ev.offset_y()));
    let shown = (f64::from(canvas.client_width()), f64::from(canvas.client_height()));
    Some(scale_point(offset, shown, frame))
}

/// The X button number of a DOM button: 0 left, 1 middle, 2 right.
fn x_button(dom_button: i16) -> Option<u8> {
    match dom_button {
        0 => Some(1),
        1 => Some(2),
        2 => Some(3),
        _ => None,
    }
}

/// The computer-use pane.
#[component]
pub fn DesktopPane(ctx: Ctx) -> impl IntoView {
    load_status(ctx);
    let canvas_ref = NodeRef::<html::Canvas>::new();
    let state = move || ctx.state.with(|s| pane_state(s.desktop.status.as_ref()));
    let running = move || ctx.state.with(|s| s.desktop.status.as_ref().is_some_and(|st| st.running));

    // Redraws the canvas whenever a new frame is stored.
    Effect::new(move |_| {
        let frame = ctx.state.with(|s| s.desktop.frame.clone());
        if let (Some(frame), Some(canvas)) = (frame, canvas_ref.get()) {
            let _ = draw(&canvas, &frame);
        }
    });

    view! {
        <section class="desktop-pane" aria-label="Computer use">
            {move || match state() {
                PaneState::Loading => view! { <p>"Loading computer use status."</p> }.into_any(),
                PaneState::Off => {
                    view! { <p>"Computer use is off. Turn it on in Settings to use the virtual desktop."</p> }
                        .into_any()
                }
                PaneState::Unavailable => {
                    view! { <p>"Computer use only runs inside the sandbox image."</p> }.into_any()
                }
                PaneState::Live => view! {
                    <div class="desktop-controls">
                        <Show when=move || !running()>
                            <button type="button" on:click=move |_| start_desktop(ctx)>"Start desktop"</button>
                        </Show>
                        <Show when=running>
                            <button type="button" on:click=move |_| stop_desktop(ctx)>"Stop desktop"</button>
                        </Show>
                    </div>
                    <Show when=running>
                        <canvas
                            node_ref=canvas_ref
                            class="desktop-canvas"
                            tabindex="0"
                            aria-label="Virtual desktop"
                            on:pointermove=move |ev: web_sys::PointerEvent| {
                                if let Some(canvas) = canvas_ref.get()
                                    && let Some((x, y)) = frame_point(ctx, &canvas, &ev)
                                {
                                    send_input(ctx, DesktopInput::Move { x, y });
                                }
                            }
                            on:pointerdown=move |ev: web_sys::PointerEvent| {
                                if let Some(button) = x_button(ev.button()) {
                                    send_input(ctx, DesktopInput::Button { button, down: true });
                                }
                            }
                            on:pointerup=move |ev: web_sys::PointerEvent| {
                                if let Some(button) = x_button(ev.button()) {
                                    send_input(ctx, DesktopInput::Button { button, down: false });
                                }
                            }
                            on:wheel=move |ev: web_sys::WheelEvent| {
                                ev.prevent_default();
                                let dy = if ev.delta_y() > 0.0 { 1 } else if ev.delta_y() < 0.0 { -1 } else { 0 };
                                send_input(ctx, DesktopInput::Scroll { dx: 0, dy });
                            }
                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                ev.prevent_default();
                                send_input(ctx, DesktopInput::Key { key: ev.key(), down: true });
                            }
                            on:keyup=move |ev: web_sys::KeyboardEvent| {
                                send_input(ctx, DesktopInput::Key { key: ev.key(), down: false });
                            }
                        />
                    </Show>
                }
                .into_any(),
            }}
        </section>
    }
}
