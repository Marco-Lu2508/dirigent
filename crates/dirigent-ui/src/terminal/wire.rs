//! Browser glue of the terminal stream: opens the WebSocket on `TERM_STREAM` with `since`, feeds the connection reducer,
//! fetches snapshots on a gap and reconnects with backoff. Compiles for wasm32 only in the wasm build; the state
//! transitions are the pure reducer in `stream.rs`. Not exercised in a browser (no browser on the build host).

use dirigent_protocol::api::TermAck;
use dirigent_protocol::routes::{TERM_SNAPSHOT, TERM_STREAM};
use dirigent_types::{TermFrame, TermSnapshot, TerminalId};
use leptos::prelude::*;

use super::stream::{StreamAction, StreamEvent};
use crate::app::Ctx;

/// Path of the stream of a terminal, with `since` set to the last applied sequence number.
#[must_use]
pub fn stream_path(id: &TerminalId, since: u64) -> String {
    TERM_STREAM.replace("{id}", id.as_str()) + &format!("?since={since}")
}

/// Path of the snapshot of a terminal.
#[must_use]
pub fn snapshot_path(id: &TerminalId) -> String {
    TERM_SNAPSHOT.replace("{id}", id.as_str())
}

/// Body of the acknowledgement the client sends after applying a frame.
#[must_use]
pub fn ack_text(seq: u64) -> String {
    serde_json::to_string(&TermAck { seq }).unwrap_or_default()
}

/// Message of the stream, as the server sends it (see `crates/dirigent-server/src/terminals/ws.rs`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum WireMessage {
    /// Full screen.
    Snapshot(TermSnapshot),
    /// Screen damage since the previous frame.
    Frame(TermFrame),
}

/// Applies one wire message to the terminal of `id`. Returns the stream event the reducer must see.
pub fn apply_wire(ctx: Ctx, id: &TerminalId, message: WireMessage) -> Option<StreamEvent> {
    let mut event = None;
    ctx.state.update(|s| {
        if let Some(entry) = s.terminals.entries.get_mut(id) {
            match message {
                WireMessage::Snapshot(snap) => {
                    let seq = snap.seq;
                    entry.mirror.apply_snapshot(snap);
                    event = Some(StreamEvent::Snapshot { seq });
                }
                WireMessage::Frame(frame) => match entry.mirror.apply_frame(frame) {
                    super::mirror::ApplyOutcome::Applied => {
                        event = Some(StreamEvent::Frame { seq: entry.mirror.seq });
                    }
                    super::mirror::ApplyOutcome::Gap { .. } => event = Some(StreamEvent::Gap),
                },
            }
        }
    });
    event
}

/// Runs the action of the connection reducer. Snapshot fetches and reconnect timers are browser calls.
pub fn run_action(ctx: Ctx, id: &TerminalId, action: StreamAction) {
    match action {
        StreamAction::None => {}
        StreamAction::Connect { since } => connect(ctx, id, since),
        StreamAction::FetchSnapshot => fetch_snapshot(ctx, id.clone()),
        StreamAction::Retry(delay) => retry_later(ctx, id, delay),
    }
}

/// Fetches the snapshot of a terminal and applies it. A failure leaves the stream waiting for the next gap.
pub fn fetch_snapshot(ctx: Ctx, id: TerminalId) {
    leptos::task::spawn_local(async move {
        let url = snapshot_path(&id);
        let result =
            gloo_net::http::Request::get(&url).credentials(web_sys::RequestCredentials::Include).send().await;
        let Ok(response) = result else {
            return;
        };
        if let Ok(snap) = response.json::<TermSnapshot>().await {
            ctx.state.update(|s| {
                s.terminals.apply_snapshot(&id, snap);
            });
        }
    });
}

/// Feeds an event to the connection reducer of a terminal and runs the action it returns.
pub fn feed(ctx: Ctx, id: &TerminalId, event: StreamEvent) {
    let action = ctx.state.try_update(|s| s.terminals.entries.get_mut(id).map(|e| e.stream.apply(event)));
    if let Some(Some(action)) = action {
        run_action(ctx, id, action);
    }
}

#[cfg(target_arch = "wasm32")]
fn connect(ctx: Ctx, id: &TerminalId, since: u64) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::{MessageEvent, WebSocket};

    let Some(location) = web_sys::window().map(|w| w.location()) else {
        return;
    };
    let scheme = if location.protocol().ok().as_deref() == Some("https:") { "wss" } else { "ws" };
    let Ok(host) = location.host() else {
        return;
    };
    let url = format!("{scheme}://{host}{}", stream_path(id, since));
    let Ok(socket) = WebSocket::new(&url) else {
        feed(ctx, id, StreamEvent::Closed);
        return;
    };
    let on_open_id = id.clone();
    let on_open = Closure::<dyn FnMut()>::new(move || feed(ctx, &on_open_id, StreamEvent::Opened));
    socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    on_open.forget();

    let on_message_id = id.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let Some(text) = event.data().as_string() else {
            return;
        };
        let Ok(message) = serde_json::from_str::<WireMessage>(&text) else {
            return;
        };
        if let Some(stream_event) = apply_wire(ctx, &on_message_id, message) {
            feed(ctx, &on_message_id, stream_event);
        }
    });
    socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();

    let on_close_id = id.clone();
    let on_close = Closure::<dyn FnMut()>::new(move || feed(ctx, &on_close_id, StreamEvent::Closed));
    socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    on_close.forget();
}

#[cfg(not(target_arch = "wasm32"))]
fn connect(_ctx: Ctx, _id: &TerminalId, _since: u64) {}

#[cfg(target_arch = "wasm32")]
fn retry_later(ctx: Ctx, id: &TerminalId, delay: std::time::Duration) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let timer_id = id.clone();
    let callback = Closure::once_into_js(move || feed(ctx, &timer_id, StreamEvent::RetryTimer));
    if let Some(window) = web_sys::window() {
        let ms = i32::try_from(delay.as_millis()).unwrap_or(i32::MAX);
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), ms);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn retry_later(_ctx: Ctx, _id: &TerminalId, _delay: std::time::Duration) {}
