//! Agent Client Protocol client for Dirigent.
//!
//! [`AcpSession::start`] runs one agent process over stdio and serves the ACP client side: it answers
//! permission requests (kept until [`AcpSession::answer_permission`] or [`AcpSession::cancel`]) and confines the
//! agent's file access to the session's working directory. Agent updates are translated to
//! [`dirigent_types::SessionEventKind`] values; other updates (user chunks, command lists, mode changes) are
//! ignored with a debug log.
//!
//! [`AcpSession::start_stream`] serves the same conversation for an agent that is not a child process: the caller
//! attaches a pair of byte streams and an [`AgentLifecycle`] (how the agent ends and how to kill it) as an
//! [`AttachedStream`]. This is how an agent inside a sandbox container is reached through the engine's exec stream.
//! Everything above behaves the same over both.

mod actor;
mod auth;
mod compaction;
mod config;
mod connection;
mod error;
mod event;
mod fs;
mod mapping;
mod permissions;
mod probe;
mod prompt;
mod resume;
mod session;
mod shared;
mod stderr;
mod supervisor;
mod tool_map;
mod transport;

pub use auth::AcpAuth;
pub use config::{AcpSessionConfig, AgentCommand};
pub use error::AcpError;
pub use event::AcpEvent;
pub use probe::{AcpProbe, ProbeOptions, ProbeReport};
pub use resume::{ResumeOutcome, ResumeVia};
pub use session::AcpSession;
pub use transport::{AgentLifecycle, AttachedStream};
