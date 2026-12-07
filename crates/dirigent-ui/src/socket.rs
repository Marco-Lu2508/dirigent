//! The event WebSocket and its reconnect loop. Browser glue.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use dirigent_protocol::routes::EVENTS;
use dirigent_protocol::ws::{ClientMessage, ServerMessage};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{CloseEvent, MessageEvent, WebSocket};

use crate::backoff::Backoff;

/// Interval between keep-alive pings.
const PING_EVERY: Duration = Duration::from_secs(25);

thread_local! {
    static SOCKET: RefCell<Option<WebSocket>> = const { RefCell::new(None) };
    static BACKOFF: RefCell<Backoff> = const { RefCell::new(Backoff::new()) };
    static PING_STARTED: RefCell<bool> = const { RefCell::new(false) };
}

/// Something the socket reports to the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketEvent {
    /// A decoded server message. Boxed because it is much larger than [`SocketEvent::Closed`].
    Message(Box<ServerMessage>),
    /// The connection ended; a reconnect is already scheduled.
    Closed,
    /// A browser frame or refusal of the frame stream; see [`crate::browser::wire::BrowserWire`].
    Browser(crate::browser::wire::BrowserWire),
}

/// The `ws(s)://` URL of [`EVENTS`] on the page's own host.
#[must_use]
pub fn events_url() -> Option<String> {
    let location = web_sys::window()?.location();
    let scheme = if location.protocol().ok()? == "https:" { "wss" } else { "ws" };
    let host = location.host().ok()?;
    Some(format!("{scheme}://{host}{EVENTS}"))
}

/// Opens the event socket and reports its traffic to `on_event`. Replaces any socket that is still open.
pub fn connect(on_event: Rc<dyn Fn(SocketEvent)>) {
    let Some(url) = events_url() else {
        return;
    };
    let Ok(socket) = WebSocket::new(&url) else {
        schedule_reconnect(on_event);
        return;
    };
    let message_sink = on_event.clone();
    let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let Some(text) = event.data().as_string() else {
            return;
        };
        // Browser frames travel on this socket too, but they are not event-stream messages.
        if let Some(wire) = crate::browser::wire::parse(&text) {
            (*message_sink)(SocketEvent::Browser(wire));
            return;
        }
        // A frame that does not decode is dropped; the sequence check catches the hole it leaves.
        if let Ok(message) = serde_json::from_str::<ServerMessage>(&text) {
            if matches!(message, ServerMessage::Hello { .. }) {
                BACKOFF.with(|b| b.borrow_mut().reset());
            }
            (*message_sink)(SocketEvent::Message(Box::new(message)));
        }
    });
    socket.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    // The closure must outlive the socket; it is dropped with the page.
    onmessage.forget();

    let close_sink = on_event.clone();
    let onclose = Closure::<dyn FnMut(CloseEvent)>::new(move |_: CloseEvent| {
        SOCKET.with(|s| s.borrow_mut().take());
        (*close_sink)(SocketEvent::Closed);
        schedule_reconnect(close_sink.clone());
    });
    socket.set_onclose(Some(onclose.as_ref().unchecked_ref()));
    onclose.forget();

    SOCKET.with(|s| *s.borrow_mut() = Some(socket));
    start_ping_loop();
}

/// Sends a text message of the browser frame stream if the socket is open. Returns whether it was sent.
pub fn send_text(text: &str) -> bool {
    SOCKET.with(|s| match s.borrow().as_ref() {
        Some(socket) if socket.ready_state() == WebSocket::OPEN => socket.send_with_str(text).is_ok(),
        _ => false,
    })
}

/// Sends a client message if the socket is open. Returns whether it was sent.
pub fn send(message: &ClientMessage) -> bool {
    let Ok(text) = serde_json::to_string(message) else {
        return false;
    };
    SOCKET.with(|s| match s.borrow().as_ref() {
        Some(socket) if socket.ready_state() == WebSocket::OPEN => socket.send_with_str(&text).is_ok(),
        _ => false,
    })
}

fn schedule_reconnect(on_event: Rc<dyn Fn(SocketEvent)>) {
    let delay = BACKOFF.with(|b| b.borrow_mut().next_delay());
    let Some(window) = web_sys::window() else {
        return;
    };
    let retry = Closure::once_into_js(move || connect(on_event));
    let millis = i32::try_from(delay.as_millis()).unwrap_or(10_000);
    // A failed timer registration only delays the retry; the next close triggers another attempt.
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(retry.unchecked_ref(), millis);
}

/// Starts the keep-alive ping once per page. Pings go out only while a socket is open.
fn start_ping_loop() {
    if PING_STARTED.with(|started| started.replace(true)) {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    let tick = Closure::<dyn FnMut()>::new(|| {
        send(&ClientMessage::Ping);
    });
    let millis = i32::try_from(PING_EVERY.as_millis()).unwrap_or(25_000);
    let _ =
        window.set_interval_with_callback_and_timeout_and_arguments_0(tick.as_ref().unchecked_ref(), millis);
    tick.forget();
}
