//! Test fixtures for the browser (P4 PB2). Compiled only with the `testkit` feature.

pub mod fake_cdp;

pub use fake_cdp::{FakeCdp, Handler, Reply};
