//! SQLite storage for Dirigent: sessions, the per-session event log, browser auth sessions and settings.
//!
//! The event log is the source of truth for transcripts; [`Store::load_transcript`] folds it with
//! [`dirigent_types::Transcript::apply`], the same reducer the browser uses. Every operation goes through one
//! connection guarded by a mutex, so a [`Store`] can be shared across threads.

pub mod attachments;
mod auth;
pub mod canvas;
pub mod catalog;
mod chat;
mod error;
mod events;
pub mod forge_accounts;
mod migrations;
pub mod orch;
pub mod projects;
pub mod queue;
pub mod scripts;
mod secrets;
mod session_ops;
mod sessions;
mod settings;
pub mod snapshot;
mod store;
pub mod usage;
mod usage_api;

pub use attachments::AttachmentRecord;
pub use auth::AuthSession;
pub use canvas::{CanvasError, CanvasStore};
pub use catalog::AgentDefRow;
pub use error::StoreError;
pub use queue::QUEUE_CAP;
pub use secrets::{SecretError, SecretStore};
pub use sessions::{DetailPatch, SessionOrigin};
pub use snapshot::{SnapshotInfo, now_unix_ms, snapshot_database, verify_database};
pub use store::Store;
