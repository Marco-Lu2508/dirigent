//! Agent Client Protocol client for Dirigent. Implemented in task P0-T2.
//!
//! Wraps the official `agent-client-protocol` crate: starts the agent process, runs the connection, translates
//! ACP session updates into [`dirigent_types::SessionEventKind`] values and serves the client-side capabilities
//! (permission requests, file reads and writes confined to the session's working directory).
