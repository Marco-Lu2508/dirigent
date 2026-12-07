//! The frame viewer of the browser pane (P4 PB11): the shown tab's latest frame as an image, with the cursor overlay on top.
//! The frame is a `data:` URL built from the base64 JPEG. The pacer is released on the image's load or error event, so a
//! stuck decode cannot hold the pane. Pointer and key input is handed to the pane, which decides what to send.

use leptos::ev::{Event, KeyboardEvent, PointerEvent};
use leptos::prelude::*;

use super::logic::jpeg_data_url;
use super::overlay::CursorOverlay;
use crate::app::Ctx;

/// The image of the shown tab with the cursor overlay. Empty until the first frame arrives.
#[component]
pub fn Viewer(
    ctx: Ctx,
    on_press: Callback<(f64, f64)>,
    on_release: Callback<(f64, f64)>,
    on_key: Callback<String>,
) -> impl IntoView {
    let shown = move || ctx.state.with(|s| s.browser.shown_frame().cloned());
    let decoded = move || ctx.state.update(|s| s.browser.frame_decoded());
    view! {
        <div
            class="browser-viewer"
            role="region"
            aria-label="Browser page"
            tabindex="0"
            on:pointerdown=move |ev: PointerEvent| on_press.run((f64::from(ev.offset_x()), f64::from(ev.offset_y())))
            on:pointerup=move |ev: PointerEvent| on_release.run((f64::from(ev.offset_x()), f64::from(ev.offset_y())))
            on:keydown=move |ev: KeyboardEvent| on_key.run(ev.key())
        >
            {move || {
                shown().map(|frame| {
                    let src = jpeg_data_url(&frame.jpeg_base64);
                    let natural = (frame.width, frame.height);
                    let cursor = frame.cursor;
                    view! {
                        <div class="browser-stage">
                            <img
                                class="browser-frame"
                                src=src
                                alt="Page of the browser tab"
                                width=frame.width
                                height=frame.height
                                on:load=move |_: Event| decoded()
                                on:error=move |_: web_sys::ErrorEvent| decoded()
                            />
                            <CursorOverlay natural=natural cursor=cursor />
                        </div>
                    }
                })
            }}
        </div>
    }
}
