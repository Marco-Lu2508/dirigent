//! Pure text algorithms for Dirigent: line diffs, unified-patch parsing and building, word spans,
//! row layout and three-way merge with its composer.
//!
//! The crate depends on `dirigent-types` and `similar` only, so it compiles for the server and for
//! WebAssembly alike. It never spawns processes and never touches the file system.

pub mod build;
pub mod compose;
pub mod layout;
pub mod lines;
pub mod merge3;
mod pairs;
pub mod patch;
pub mod words;
