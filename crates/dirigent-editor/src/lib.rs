//! Editor core for Dirigent: rope text buffers, search and syntax highlighting.
//!
//! ED1 provides the rope buffer ([`buffer`]), the line model ([`lines`]) and the error type ([`error`]).
//! The crate depends on `dirigent-types` only and compiles for the server and for WebAssembly alike.
//! It never spawns processes and never touches the file system.

pub mod actions;
pub mod buffer;
pub mod cursor;
pub mod edit;
pub mod error;
#[cfg(feature = "highlight")]
pub mod highlight;
pub mod history;
pub mod lines;
