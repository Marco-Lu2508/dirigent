//! P-DESK1 acceptance: the XTEST request bytes, the keycode map and the sink cache, without an X server.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::sync::{Arc, Mutex};

use dirigent_desktop::input::{Action, InputError, XTestSink};
use dirigent_desktop::xtest::{KeycodeMap, SinkCache, X11XTestSink, fake_input_request};
use x11rb::protocol::xproto::MOTION_NOTIFY_EVENT;
use x11rb::protocol::xproto::{BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::FakeInputRequest;

/// Major opcode the test server assigns to XTEST; any value works, the encoder only copies it.
const MAJOR: u8 = 133;
/// Minor opcode of `XTestFakeInput` in the XTEST protocol.
const MINOR_FAKE_INPUT: u8 = 2;
/// Total length of a `FakeInput` request in bytes (9 words).
const FAKE_INPUT_LEN: usize = 36;

/// The bytes of `XTestFakeInput` as the protocol lays them out: header, type, detail, time, root, rootX, rootY,
/// deviceid. Integers are in the native byte order, as the `x11rb` encoder writes them.
fn expected_bytes(type_: u8, detail: u8, root: u32, x: i16, y: i16) -> Vec<u8> {
    let mut b = vec![0_u8; FAKE_INPUT_LEN];
    b[0] = MAJOR;
    b[1] = MINOR_FAKE_INPUT;
    let words = u16::try_from(FAKE_INPUT_LEN / 4).unwrap();
    b[2..4].copy_from_slice(&words.to_ne_bytes());
    b[4] = type_;
    b[5] = detail;
    // bytes 6..8 unused, bytes 8..12 time (CurrentTime = 0)
    b[12..16].copy_from_slice(&root.to_ne_bytes());
    // bytes 16..24 unused
    b[24..26].copy_from_slice(&x.to_ne_bytes());
    b[26..28].copy_from_slice(&y.to_ne_bytes());
    // bytes 28..35 unused, byte 35 deviceid (0)
    b
}

/// Encodes a request the way the connection sends it.
fn encode(request: FakeInputRequest) -> Vec<u8> {
    let (bufs, fds) = request.serialize(MAJOR);
    assert!(fds.is_empty());
    bufs[0].to_vec()
}

const ROOT: u32 = 0x0000_0123;

/// Key press of keycode 38 (the `a` key of the US layout) is `XTestFakeInput` type `KeyPress` with detail 38.
#[test]
fn key_press_request_bytes() {
    let bytes = encode(fake_input_request(KEY_PRESS_EVENT, 38, ROOT, 0, 0));
    assert_eq!(bytes, expected_bytes(KEY_PRESS_EVENT, 38, ROOT, 0, 0));
}

#[test]
fn key_release_request_bytes() {
    let bytes = encode(fake_input_request(KEY_RELEASE_EVENT, 38, ROOT, 0, 0));
    assert_eq!(bytes, expected_bytes(KEY_RELEASE_EVENT, 38, ROOT, 0, 0));
}

/// Motion is an absolute move (detail 0) to the root coordinates.
#[test]
fn motion_request_bytes_carry_root_coordinates() {
    let bytes = encode(fake_input_request(MOTION_NOTIFY_EVENT, 0, ROOT, 100, 200));
    assert_eq!(bytes, expected_bytes(MOTION_NOTIFY_EVENT, 0, ROOT, 100, 200));
}

#[test]
fn button_press_and_release_request_bytes() {
    let press = encode(fake_input_request(BUTTON_PRESS_EVENT, 1, ROOT, 0, 0));
    assert_eq!(press, expected_bytes(BUTTON_PRESS_EVENT, 1, ROOT, 0, 0));
    let release = encode(fake_input_request(BUTTON_RELEASE_EVENT, 1, ROOT, 0, 0));
    assert_eq!(release, expected_bytes(BUTTON_RELEASE_EVENT, 1, ROOT, 0, 0));
}

/// Scroll steps are button 4 (up) and 5 (down): one press and release each, as the dispatch sends them.
#[test]
fn scroll_down_step_is_button_five() {
    let bytes = encode(fake_input_request(BUTTON_PRESS_EVENT, 5, ROOT, 0, 0));
    assert_eq!(bytes[5], 5, "detail is the wheel button");
}

/// Canned `GetKeyboardMapping` reply: first keycode 8, two keysyms per keycode; keycode 9 has no keysym.
#[test]
fn keycode_map_reads_the_bound_keycodes_of_a_canned_reply() {
    let map = KeycodeMap::from_mapping(8, 2, &[0x61, 0x41, 0, 0, 0x62, 0x42]);
    assert!(map.is_bound(8));
    assert!(!map.is_bound(9), "a keycode without a keysym is unbound");
    assert!(map.is_bound(10));
    assert!(!map.is_bound(7), "below the read range");
    assert!(!map.is_bound(11), "above the read range");
}

/// A sink whose calls land in a shared log.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }
}

struct Recorder(Log);

impl XTestSink for Recorder {
    fn fake_key(&mut self, keycode: u8, down: bool) -> Result<(), InputError> {
        self.0.push(format!("key {keycode} {down}"));
        Ok(())
    }
    fn fake_motion(&mut self, x: i16, y: i16) -> Result<(), InputError> {
        self.0.push(format!("motion {x} {y}"));
        Ok(())
    }
    fn fake_button(&mut self, button: u8, down: bool) -> Result<(), InputError> {
        self.0.push(format!("button {button} {down}"));
        Ok(())
    }
}

/// The cache opens the sink once for the running display and reuses it.
#[test]
fn sink_cache_opens_once_and_reuses_the_sink() {
    let log = Log::default();
    let opened = Arc::new(Mutex::new(0_u32));
    let (log2, opened2) = (log.clone(), Arc::clone(&opened));
    let cache = SinkCache::new(Arc::new(move |_display: &str| {
        *opened2.lock().unwrap() += 1;
        Ok(Box::new(Recorder(log2.clone())) as Box<dyn XTestSink + Send>)
    }));
    cache.send(":99", &Action::Move { x: 1, y: 2 }).unwrap();
    cache.send(":99", &Action::Move { x: 3, y: 4 }).unwrap();
    assert_eq!(*opened.lock().unwrap(), 1, "one sink per desktop");
    assert_eq!(*log.0.lock().unwrap(), vec!["motion 1 2".to_owned(), "motion 3 4".to_owned()]);
}

/// A failed open is `Unsupported` and leaves nothing cached: the next send tries again.
#[test]
fn sink_cache_reports_unsupported_when_the_open_fails() {
    let opened = Arc::new(Mutex::new(0_u32));
    let opened2 = Arc::clone(&opened);
    let cache = SinkCache::new(Arc::new(move |_display: &str| {
        *opened2.lock().unwrap() += 1;
        Err(InputError::Unsupported)
    }));
    assert_eq!(cache.send(":99", &Action::Move { x: 1, y: 2 }), Err(InputError::Unsupported));
    assert_eq!(cache.send(":99", &Action::Move { x: 1, y: 2 }), Err(InputError::Unsupported));
    assert_eq!(*opened.lock().unwrap(), 2, "a failed open is not cached");
}

/// No X server is needed to see that an unreachable display is refused with the typed error.
#[test]
fn connecting_to_a_missing_display_is_unsupported() {
    let result = X11XTestSink::connect(":77777");
    assert!(matches!(result, Err(InputError::Unsupported)));
}
