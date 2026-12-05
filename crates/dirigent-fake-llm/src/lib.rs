//! `dirigent-fake-llm`: a scripted OpenAI-compatible chat completions server for tests.
//!
//! The server only listens on loopback addresses and never makes outbound requests. Each chat
//! completion request consumes one reply from a JSON script, in order.

#![forbid(unsafe_code)]

pub mod script;
pub mod server;
pub mod wire;

pub use script::{Cursor, Reply, RequestView, Script, ScriptError, ToolCall, When};
pub use server::{ServeError, router, serve, serve_on};
