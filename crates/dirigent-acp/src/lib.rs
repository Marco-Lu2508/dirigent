//! Agent Client Protocol client for Dirigent.
//!
//! [`AcpSession::start`] runs one agent process over stdio and serves the ACP client side: it answers
//! permission requests (kept until [`AcpSession::answer_permission`] or [`AcpSession::cancel`]) and confines the
//! agent's file access to the session's working directory. Agent updates are translated to
//! [`dirigent_types::SessionEventKind`] values; other updates (user chunks, command lists, mode changes) are
//! ignored with a debug log.

mod actor;
mod config;
mod connection;
mod error;
mod event;
mod fs;
mod mapping;
mod permissions;
mod session;
mod shared;
mod stderr;
mod supervisor;
mod tool_map;

pub use config::{AcpSessionConfig, AgentCommand};
pub use error::AcpError;
pub use event::AcpEvent;
pub use session::AcpSession;
