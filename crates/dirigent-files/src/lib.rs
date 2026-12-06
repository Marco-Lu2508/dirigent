//! Server-side file access for Dirigent (P2): path safety and workspace root resolution.
//!
//! Every path comes from the client as a [`WorkspacePath`]. [`WorkspaceRoot`] canonicalises a project root once and
//! resolves client paths under it; a path whose real location lies outside the root is never returned. The crate
//! uses blocking `std::fs` calls and must be called from `spawn_blocking` on the async runtime.

pub mod error;
pub mod kind;
pub mod list;
pub mod markdown;
pub mod path;
pub mod root;

pub use dirigent_types::WorkspacePath;
pub use error::FilesError;
pub use kind::kind_of;
pub use list::{Listing, list_dir, list_dir_counted};
pub use markdown::render_markdown;
pub use root::WorkspaceRoot;
