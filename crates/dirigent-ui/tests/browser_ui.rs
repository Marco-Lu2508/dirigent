//! PB11 acceptance tests: the pure logic of the browser pane, run natively. The modules are included by path, as the theme
//! tests include theirs: they are plain Rust over `dirigent-types` and `serde_json`. DOM and canvas code is only compiled
//! for wasm32 (see the check pass), not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/browser/annotate.rs"]
mod annotate;
#[path = "../src/browser/logic.rs"]
mod logic;
#[path = "../src/browser/state.rs"]
mod state;
#[path = "../src/browser/wire.rs"]
mod wire;

use dirigent_types::{BrowserAction, BrowserEvent, BrowserFrame, Rect, SessionId, TabId};
use logic::{MAX_FRAME_BYTES, Pacer, Takeover, Throttle, decide, decoded_len, scale_cursor};
use state::{BrowserState, FRAME_TOO_LARGE, UNAVAILABLE};

fn frame(tab: &str, b64: String) -> BrowserFrame {
    BrowserFrame { tab: TabId::new(tab), seq: 1, width: 10, height: 10, jpeg_base64: b64, cursor: None }
}

/// A base64 string whose decoded length is `len` bytes, built at run time (no key-like data is stored).
fn b64_of_len(len: usize) -> String {
    // Base64 of `len` bytes has ceil(len / 3) * 4 characters, the last group padded with (3 - len % 3) % 3 '='.
    let total = len.div_ceil(3) * 4;
    let pad = (3 - len % 3) % 3;
    let mut s = "A".repeat(total - pad);
    s.push_str(&"=".repeat(pad));
    s
}

/// Acceptance 1: the cursor maps from natural to displayed pixels; a zero natural size gives `None`.
#[test]
fn cursor_scales_from_natural_to_displayed() {
    assert_eq!(scale_cursor((100.0, 50.0), (1000, 500), (500.0, 250.0)), Some((50.0, 25.0)));
    assert_eq!(scale_cursor((100.0, 50.0), (0, 500), (500.0, 250.0)), None);
    assert_eq!(scale_cursor((100.0, 50.0), (1000, 0), (500.0, 250.0)), None);
    assert_eq!(scale_cursor((f64::NAN, 1.0), (1000, 500), (500.0, 250.0)), None);
    assert_eq!(scale_cursor((1001.0, 1.0), (1000, 500), (500.0, 250.0)), None);
}

/// Acceptance 2: a 3-byte frame is ignored without a notice; a frame of 1 MiB + 1 is dropped and the notice is set.
#[test]
fn frame_size_policy_ignores_tiny_and_drops_huge() {
    assert_eq!(decoded_len(&b64_of_len(3)), 3);
    assert_eq!(decide(decoded_len(&b64_of_len(3))), logic::FrameDecision::Ignore);

    let mut s = BrowserState::default();
    s.set_own("own");
    s.apply_event(&BrowserEvent::Frame(frame("t1", b64_of_len(3))));
    assert_eq!(s.notice, None);
    assert!(s.frames.is_empty());

    let huge = b64_of_len(MAX_FRAME_BYTES + 1);
    assert_eq!(decoded_len(&huge), MAX_FRAME_BYTES + 1);
    s.apply_event(&BrowserEvent::Frame(frame("t1", huge)));
    assert_eq!(s.notice, Some(FRAME_TOO_LARGE));
    assert!(s.frames.is_empty());
}

/// Acceptance 3: a click sends `on=true`; a second click while the request is in flight sends nothing; after the
/// confirmation the next click sends `on=false`.
#[test]
fn takeover_button_sends_one_request_per_click() {
    let mut t = Takeover::default();
    assert_eq!(t.click(), Some(true));
    assert_eq!(t.click(), None);
    t.confirm(true);
    assert_eq!(t.click(), Some(false));
    t.fail();
    assert_eq!(t.click(), Some(false));
}

/// Acceptance 4: a burst of 100 events inside one second yields at most 31 `browser.input` messages.
#[test]
fn input_is_throttled_to_thirty_per_second() {
    let mut throttle = Throttle::default();
    let sent = (0..100).filter(|i| throttle.allow(f64::from(*i) * 10.0)).count();
    assert!(sent <= 31, "sent {sent}");
    assert_eq!(sent, 25);
    let mut fresh = Throttle::default();
    assert!(!fresh.allow(f64::NAN));
}

/// The pacer paints one frame at a time and keeps only the newest waiting frame.
#[test]
fn pacer_keeps_the_newest_waiting_frame() {
    let mut p = Pacer::default();
    assert_eq!(p.offer(1), Some(1));
    assert_eq!(p.offer(2), None);
    assert_eq!(p.offer(3), None);
    assert_eq!(p.finish(), Some(3));
    assert_eq!(p.finish(), None);
    assert_eq!(p.offer(4), Some(4));
}

/// The takeover mirror of the pane follows the events of its own session only.
#[test]
fn takeover_event_of_another_session_is_ignored() {
    let mut s = BrowserState::default();
    s.set_own("own");
    s.apply_event(&BrowserEvent::Takeover { session: SessionId::new("other"), on: true });
    assert!(!s.takeover_on());
    s.apply_event(&BrowserEvent::Takeover { session: SessionId::new("own"), on: true });
    assert!(s.takeover_on());
}

/// A tab opened for another session is not listed.
#[test]
fn tabs_of_another_session_are_not_listed() {
    let mut s = BrowserState::default();
    s.set_own("own");
    s.apply_event(&BrowserEvent::TabOpened { tab: TabId::new("a"), session: SessionId::new("other") });
    assert_eq!(s.tabs.len(), 0);
    s.apply_event(&BrowserEvent::TabOpened { tab: TabId::new("b"), session: SessionId::new("own") });
    assert_eq!(s.tabs, vec![TabId::new("b")]);
    assert_eq!(s.active, Some(TabId::new("b")));
}

/// The draft checks of an annotation: the server limits, in the documented order.
#[test]
fn annotation_draft_limits() {
    let inside = Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 };
    let vp = (100.0, 100.0);
    assert!(annotate::validate_draft(0, "ok", &inside, vp).is_ok());
    assert_eq!(annotate::validate_draft(50, "ok", &inside, vp), Err(annotate::DraftError::TooMany));
    let long = "x".repeat(annotate::MAX_NOTE_CHARS + 1);
    assert_eq!(annotate::validate_draft(0, &long, &inside, vp), Err(annotate::DraftError::NoteTooLong));
    assert_eq!(annotate::validate_draft(0, "a\u{7}b", &inside, vp), Err(annotate::DraftError::NoteControl));
    let outside = Rect { x: 95.0, y: 0.0, w: 10.0, h: 10.0 };
    assert_eq!(annotate::validate_draft(0, "ok", &outside, vp), Err(annotate::DraftError::BoxInvalid));
    let drawn = annotate::rect_from_drag((10.0, 10.0), (0.0, 0.0));
    assert_eq!((drawn.x, drawn.y, drawn.w, drawn.h), (0.0, 0.0, 10.0, 10.0));
}

/// Client messages have the shapes the server reads.
#[test]
fn wire_messages_match_the_server_shape() {
    let tab = TabId::new("t1");
    let subscribe: serde_json::Value = serde_json::from_str(&wire::subscribe_text(&tab)).unwrap();
    assert_eq!(subscribe, serde_json::json!({ "type": "browser.subscribe", "tab": "t1" }));
    let text = wire::input_text(&tab, &BrowserAction::Scroll { dy: -40 });
    assert!(text.contains(r#""kind":"scroll""#));
    assert_eq!(wire::tab_path("/x/{tab}/share", &TabId::new("../bad")), None);
}

/// Acceptance 5 (native part): page text is kept as data; the share status is fixed text with the count.
#[test]
fn share_status_is_fixed_text_with_the_count() {
    assert_eq!(logic::share_status(0), "Page shared. No console errors.");
    assert_eq!(logic::share_status(1), "Page shared. 1 console error.");
    assert_eq!(logic::share_status(3), "Page shared. 3 console errors.");
}

/// Honest availability: a server-reported unavailable reason hides the controls even when a stale session
/// string is present, and clearing it with a session makes the pane available again.
#[test]
fn unavailable_reason_wins_over_a_session_string() {
    let mut s = BrowserState::default();
    assert!(!s.available());
    s.set_own("own");
    assert!(s.available());
    s.set_unavailable_reason(Some("no headless browser configured".to_owned()));
    assert!(!s.available(), "the reported reason must win over the stale session");
    assert_eq!(UNAVAILABLE, "The browser is not available on this server.");
    s.set_unavailable_reason(None);
    assert!(s.available());
}
