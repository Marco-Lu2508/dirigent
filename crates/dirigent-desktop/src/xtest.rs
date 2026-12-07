//! The real XTEST sink: `xtest::fake_input` over a pure-Rust `x11rb` connection to the virtual display.
//!
//! Every request is built by [`fake_input_request`] and sent with [`send`], so the bytes the sink writes are the bytes
//! the tests compare. No unsafe code: the connection is `RustConnection`, the XTEST bindings are generated safe Rust.

use std::sync::Arc;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
    MOTION_NOTIFY_EVENT, Window,
};
use x11rb::protocol::xtest::{ConnectionExt as _, FakeInputRequest, fake_input};
use x11rb::rust_connection::RustConnection;

use crate::input::{Action, InputError, XTestSink, dispatch};

/// Opens an XTEST sink for a display name such as `:99`. Blocking, like the frame source.
pub type InputFactory = Arc<dyn Fn(&str) -> Result<Box<dyn XTestSink + Send>, InputError> + Send + Sync>;

/// `CurrentTime`: the server stamps the event with its own clock.
const CURRENT_TIME: u32 = 0;
/// `detail` of a motion event: 0 means the root coordinates are absolute.
const ABSOLUTE_MOTION: u8 = 0;

/// The XTEST sink of the running desktop: made on first use, dropped with the desktop by [`SinkCache::clear`].
pub struct SinkCache {
    factory: InputFactory,
    sink: std::sync::Mutex<Option<Box<dyn XTestSink + Send>>>,
}

impl SinkCache {
    /// An empty cache that opens sinks with `factory`.
    #[must_use]
    pub fn new(factory: InputFactory) -> Self {
        Self { factory, sink: std::sync::Mutex::new(None) }
    }

    /// Sends one action to `display`, opening the sink first when none is cached. A failed open leaves nothing cached.
    ///
    /// # Errors
    /// [`InputError::Unsupported`] when no sink can be opened, otherwise the error of the dispatch.
    pub fn send(&self, display: &str, action: &Action) -> Result<(), InputError> {
        let mut slot = self.sink.lock().map_err(|_| InputError::SinkFailed)?;
        if slot.is_none() {
            *slot = Some((self.factory)(display)?);
        }
        let sink = slot.as_mut().ok_or(InputError::SinkFailed)?;
        dispatch(sink.as_mut(), action)
    }

    /// Drops the cached sink, closing its connection. Called when the desktop stops or is replaced.
    pub fn clear(&self) {
        if let Ok(mut slot) = self.sink.lock() {
            *slot = None;
        }
    }
}

/// The XTEST sink of one display. Dropped with its desktop on stop.
pub struct X11XTestSink {
    conn: RustConnection,
    root: Window,
    keycodes: KeycodeMap,
}

/// The `XTestFakeInput` request for one event: `type_` is the event type, `detail` the keycode or button (or 0 for an
/// absolute motion), `(x, y)` the root coordinates used by motion events.
#[must_use]
pub fn fake_input_request(type_: u8, detail: u8, root: Window, x: i16, y: i16) -> FakeInputRequest {
    FakeInputRequest { type_, detail, time: CURRENT_TIME, root, root_x: x, root_y: y, deviceid: 0 }
}

/// Sends one `XTestFakeInput` request and flushes it, so the event reaches the server before the call returns.
///
/// # Errors
/// [`InputError::SinkFailed`] when the connection refuses the request.
pub fn send(conn: &RustConnection, request: FakeInputRequest) -> Result<(), InputError> {
    let FakeInputRequest { type_, detail, time, root, root_x, root_y, deviceid } = request;
    fake_input(conn, type_, detail, time, root, root_x, root_y, deviceid)
        .map_err(|_| InputError::SinkFailed)?;
    conn.flush().map_err(|_| InputError::SinkFailed)
}

/// The keycodes the server binds, read from one `GetKeyboardMapping` reply. Pure: the tests build it from canned data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeycodeMap {
    first: u8,
    /// One flag per keycode from `first`: `true` when at least one keysym of the keycode is set.
    bound: Vec<bool>,
}

impl KeycodeMap {
    /// Builds the map from the reply fields: `keysyms` holds `keysyms_per_keycode` entries per keycode, from `first`.
    #[must_use]
    pub fn from_mapping(first: u8, keysyms_per_keycode: u8, keysyms: &[u32]) -> Self {
        let per = usize::from(keysyms_per_keycode.max(1));
        let bound = keysyms.chunks(per).map(|chunk| chunk.iter().any(|&sym| sym != 0)).collect();
        Self { first, bound }
    }

    /// Whether the server binds a keysym to `keycode`. Keycodes outside the read range are unbound.
    #[must_use]
    pub fn is_bound(&self, keycode: u8) -> bool {
        keycode
            .checked_sub(self.first)
            .and_then(|offset| self.bound.get(usize::from(offset)))
            .copied()
            .unwrap_or(false)
    }
}

/// Reads the keycode map of the server: one `GetKeyboardMapping` for the whole keycode range.
fn read_keycodes(conn: &RustConnection, min: u8, max: u8) -> Result<KeycodeMap, InputError> {
    let count = max.checked_sub(min).and_then(|d| d.checked_add(1)).ok_or(InputError::Unsupported)?;
    let reply = conn
        .get_keyboard_mapping(min, count)
        .map_err(|_| InputError::Unsupported)?
        .reply()
        .map_err(|_| InputError::Unsupported)?;
    Ok(KeycodeMap::from_mapping(min, reply.keysyms_per_keycode, &reply.keysyms))
}

impl X11XTestSink {
    /// Connects to `display`, checks that the server has XTEST 2.2 and caches its keyboard mapping.
    ///
    /// # Errors
    /// [`InputError::Unsupported`] when the display cannot be reached, has no XTEST extension or sends no mapping.
    pub fn connect(display: &str) -> Result<Self, InputError> {
        let (conn, screen_num) =
            RustConnection::connect(Some(display)).map_err(|_| InputError::Unsupported)?;
        let version = conn.xtest_get_version(2, 2).map_err(|_| InputError::Unsupported)?;
        version.reply().map_err(|_| InputError::Unsupported)?;
        let setup = conn.setup();
        let root = setup.roots.get(screen_num).ok_or(InputError::Unsupported)?.root;
        let keycodes = read_keycodes(&conn, setup.min_keycode, setup.max_keycode)?;
        Ok(Self { conn, root, keycodes })
    }

    /// The factory the supervisor uses to open the sink of a running display.
    #[must_use]
    pub fn factory() -> InputFactory {
        Arc::new(|display| Ok(Box::new(Self::connect(display)?) as Box<dyn XTestSink + Send>))
    }
}

impl XTestSink for X11XTestSink {
    fn fake_key(&mut self, keycode: u8, down: bool) -> Result<(), InputError> {
        // A keycode the server does not bind is an unknown key: refused with the typed error, nothing is sent.
        if !self.keycodes.is_bound(keycode) {
            return Err(InputError::UnknownKeysym);
        }
        let type_ = if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
        send(&self.conn, fake_input_request(type_, keycode, self.root, 0, 0))
    }

    fn fake_motion(&mut self, x: i16, y: i16) -> Result<(), InputError> {
        send(&self.conn, fake_input_request(MOTION_NOTIFY_EVENT, ABSOLUTE_MOTION, self.root, x, y))
    }

    fn fake_button(&mut self, button: u8, down: bool) -> Result<(), InputError> {
        let type_ = if down { BUTTON_PRESS_EVENT } else { BUTTON_RELEASE_EVENT };
        send(&self.conn, fake_input_request(type_, button, self.root, 0, 0))
    }
}
