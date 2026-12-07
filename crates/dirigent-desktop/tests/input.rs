//! P5 PFM2 acceptance tests 1 and 2: the XTEST mapping of the desktop input and the token bucket of its events.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::time::Duration;

use dirigent_desktop::input::{Action, InputError, RateLimiter, XTestSink, dispatch};

/// A sink that records every XTEST call as text.
#[derive(Default)]
struct Recorder {
    calls: Vec<String>,
}

impl XTestSink for Recorder {
    fn fake_key(&mut self, keycode: u8, down: bool) -> Result<(), InputError> {
        self.calls.push(format!("key {keycode} {down}"));
        Ok(())
    }

    fn fake_motion(&mut self, x: i16, y: i16) -> Result<(), InputError> {
        self.calls.push(format!("motion {x} {y}"));
        Ok(())
    }

    fn fake_button(&mut self, button: u8, down: bool) -> Result<(), InputError> {
        self.calls.push(format!("button {button} {down}"));
        Ok(())
    }
}

/// Test 1: a press of `a` calls `XTestFakeKeyEvent(keycode_of(a), true)`; an unknown keysym is refused and sends nothing.
#[test]
fn key_press_of_a_calls_xtest_with_the_keycode_of_a() {
    let mut sink = Recorder::default();
    dispatch(&mut sink, &Action::Key { keysym: 0x61, down: true }).unwrap();
    assert_eq!(sink.calls, vec!["key 38 true".to_owned()]);
}

#[test]
fn unknown_keysym_is_refused_without_a_call() {
    let mut sink = Recorder::default();
    let result = dispatch(&mut sink, &Action::Key { keysym: 0xdead_beef, down: true });
    assert_eq!(result, Err(InputError::UnknownKeysym));
    assert_eq!(sink.calls.len(), 0);
}

#[test]
fn scroll_sends_one_press_and_release_per_step_and_is_capped() {
    let mut sink = Recorder::default();
    dispatch(&mut sink, &Action::Scroll { dx: 0, dy: 2 }).unwrap();
    assert_eq!(sink.calls, vec!["button 5 true", "button 5 false", "button 5 true", "button 5 false"],);
    let mut capped = Recorder::default();
    dispatch(&mut capped, &Action::Scroll { dx: 0, dy: -500 }).unwrap();
    assert_eq!(capped.calls.len(), 40, "at most 20 steps, each a press and a release");
}

/// Test 2: 50 actions in the same instant pass; the 51st is refused; after 100 ms, 5 more pass.
#[test]
fn token_bucket_passes_fifty_at_once_then_refills() {
    let mut limiter = RateLimiter::new(Duration::ZERO);
    for n in 0..50 {
        assert_eq!(limiter.take(Duration::ZERO), Ok(()), "event {n} must pass");
    }
    assert_eq!(limiter.take(Duration::ZERO), Err(InputError::RateLimited));
    let later = Duration::from_millis(100);
    for n in 0..5 {
        assert_eq!(limiter.take(later), Ok(()), "refilled event {n} must pass");
    }
    assert_eq!(limiter.take(later), Err(InputError::RateLimited));
}
