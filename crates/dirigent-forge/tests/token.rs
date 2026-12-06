#![allow(clippy::expect_used)]

//! Acceptance tests of the token type and the error messages: no path prints the token value.

use std::io;
use std::sync::{Arc, Mutex};

use dirigent_forge::{ForgeError, ForgeToken};

/// Token-shaped test value, built from plain text (no key prefix in the source).
const TOKEN: &str = "test-token-0000";

/// A writer that appends into a shared buffer, so a test can read what tracing printed.
#[derive(Clone)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().map_err(|_| io::ErrorKind::Other)?.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Test 1: the Debug form is the fixed marker.
#[test]
fn debug_hides_the_value() {
    let token = ForgeToken::from(TOKEN);
    assert_eq!(format!("{token:?}"), "ForgeToken(***)");
}

/// Test 3: the hint keeps the last four characters, or is the bare ellipsis for short tokens.
#[test]
fn hint_shows_only_the_tail() {
    assert_eq!(ForgeToken::from(TOKEN).hint(), "…0000");
    assert_eq!(ForgeToken::from("abc").hint(), "…");
    assert_eq!(ForgeToken::from("1234567").hint(), "…");
    assert_eq!(ForgeToken::from("12345678").hint(), "…5678");
}

/// Test 4: a tracing event that records the token with `?` formatting does not contain the value.
#[test]
fn tracing_output_does_not_contain_the_value() {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let writer = {
        let buffer = Arc::clone(&buffer);
        move || Sink(Arc::clone(&buffer))
    };
    let subscriber = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::INFO)
        .finish();
    let token = ForgeToken::from(TOKEN);
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(token = ?token, "forge token in use");
    });
    let captured = String::from_utf8(buffer.lock().expect("buffer lock").clone()).expect("utf8 output");
    assert!(captured.contains("ForgeToken(***)"), "the event was not recorded: {captured}");
    assert!(!captured.contains(TOKEN), "the token value was logged: {captured}");
}

/// Test 5: the `RateLimited` and `Unexpected` messages contain neither the token nor a response body that carries it.
#[test]
fn error_messages_hide_token_and_body() {
    let body = format!("{{\"message\":\"bad credentials {TOKEN}\"}}");
    let errors = [
        ForgeError::from_response(429, Some(30), &body),
        ForgeError::from_response(500, None, &body),
        ForgeError::from_response(401, None, &body),
    ];
    for error in &errors {
        let shown = error.to_string();
        assert!(!shown.contains(TOKEN), "display leaked the token: {shown}");
        assert!(!shown.contains("bad credentials"), "display leaked the body: {shown}");
        let debugged = format!("{error:?}");
        assert!(!debugged.contains(TOKEN), "debug leaked the token: {debugged}");
    }
    assert_eq!(
        ForgeError::from_response(429, Some(30), &body),
        ForgeError::RateLimited { retry_after_secs: Some(30) }
    );
    assert_eq!(ForgeError::from_response(500, None, &body), ForgeError::Unexpected { status: 500 });
}
