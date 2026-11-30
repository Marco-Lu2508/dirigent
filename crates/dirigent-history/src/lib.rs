//! Cross-agent session history for Dirigent (SES-02).
//!
//! Every coding agent keeps its conversations in its own store: JSONL files per session, a SQLite database, a
//! directory per session. A [`HistorySource`] reads one agent's store into Dirigent's own types: a
//! [`SessionMeta`] for lists and filters, and a [`dirigent_types::Transcript`] for display and search. The
//! [`SourceRegistry`] holds every source and finds what changed since the last scan, so a server restart or a
//! file-change notification costs a directory walk and a few `stat` calls, not a re-parse of every session.
//!
//! Guarantees every source gives:
//!
//! - **Read-only.** A source never writes, locks or migrates an agent's files.
//! - **No panics on foreign data.** Unknown record types and fields are ignored, invalid or truncated lines are
//!   skipped and counted ([`LoadedSession::skipped_lines`]), and a file that holds no conversation is reported as
//!   such instead of failing the scan.
//! - **Blocking, but bounded.** Every method does file I/O and must run off the async runtime (`spawn_blocking`
//!   or a dedicated thread). Files are streamed line by line; nothing reads a whole transcript into memory first.
//! - **Hermetic.** Sources resolve their directories through a [`SourceEnv`], never through the process
//!   environment directly, so tests point them at fixtures and never touch the real home directory.
//!
//! The built-in sources live in [`sources`]. Most are ports of the matching Codeg parser (Apache-2.0), reduced
//! to what Dirigent's transcript model can show.

pub mod env;
pub mod error;
pub mod jsonl;
pub mod meta;
pub mod proto;
pub mod registry;
pub mod scan;
pub mod source;
pub mod sources;
pub mod sqlite;
pub mod text;
pub mod timestamp;

pub use env::SourceEnv;
pub use error::HistoryError;
pub use meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage};
pub use registry::{KnownStamps, ScanDiff, SourceRegistry};
pub use source::{HistorySource, LoadedSession, ScanEntry};
