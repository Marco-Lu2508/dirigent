//! Server-side workspace search for Dirigent (P2): the path index that feeds the fuzzy finder and content search.
//!
//! The index is built from an `ignore` walk on a blocking thread and invalidated by file change notifications.
//! Symbolic links are never followed, and every indexed path is relative to the workspace root.

mod budget;
pub mod cancel;
pub mod content;
pub mod error;
pub mod fuzzy;
pub mod index;
mod walk;
mod watch;

pub use cancel::CancelToken;
pub use content::search_content;
pub use error::IndexError;
pub use index::{IndexEntry, IndexHandle, IndexStatus, PathIndex, build, build_blocking};
