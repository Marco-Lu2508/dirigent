//! Fake daemon crate root.
//!
//! The fake listens on a Unix socket inside an owner-only temporary directory,
//! sends `daemon_hello` first and answers protocol-7 command envelopes from a
//! [`Scenario`]. It works on `serde_json::Value` only and does not depend on
//! `dirigent-prime`, so the fake and the client cannot share a bug.

mod conn;
mod faults;
mod handlers;
mod heartbeat;
mod lifecycle;
mod queries;
mod scenario;
mod server;
mod state;
mod turns;

pub use faults::Fault;
pub use scenario::{HelloOverrides, Scenario};
pub use server::{FakePrime, FakePrimeHandle};
