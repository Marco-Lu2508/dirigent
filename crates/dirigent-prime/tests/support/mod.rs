//! Support code for the real-binary tests. Test-only; not public API.
#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

pub mod anonymise;
pub mod raw_client;
pub mod real_prime;
pub mod scenarios;
pub mod scenarios_b;

use std::io::Write;

/// Prints a skip notice that libtest does not capture, so the reason shows up in `cargo test -- --ignored`.
pub fn skip(reason: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "skipped: {reason}");
    let _ = out.flush();
}
