//! Git operations for Dirigent through the git CLI: a hardened runner, repository access,
//! the operations of the git feature, a change watcher and fixture repositories for tests.
//!
//! No process is spawned by the types in this crate's shell; `runner` only holds the policy and
//! the concurrency limit that the process code of later tasks will use.

pub mod branch;
pub mod commit;
pub mod config;
pub mod conflict;
pub mod diff;
pub mod error;
pub mod message;
pub mod operation;
pub mod paths;
pub mod repo;
pub mod runner;
pub mod stage;
pub mod stash;
pub mod status;
pub mod watch;
pub mod worktree;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use config::GitConfig;
pub use error::GitError;
pub use operation::{MergeSpec, OperationResult};
pub use runner::GitRunner;
