//! Errors of the ACP client.

/// Errors from starting an agent session and from calling [`crate::AcpSession`].
#[derive(Debug, thiserror::Error)]
pub enum AcpError {
    /// The agent process could not be started, or its working directory does not exist.
    #[error("failed to start the agent process: {0}")]
    Spawn(#[source] std::io::Error),
    /// The `initialize` handshake failed or the connection ended before it finished.
    #[error("agent initialization failed: {0}")]
    Initialize(String),
    /// The agent returned an error or an unexpected response.
    #[error("agent protocol error: {0}")]
    Protocol(String),
    /// A prompt is already running in this session.
    #[error("a prompt is already running in this session")]
    Busy,
    /// No pending permission request has this id, or the chosen option is not one it offered.
    #[error("unknown permission request: {0}")]
    UnknownPermission(String),
    /// The agent exited or the connection broke; the session accepts no further calls.
    #[error("the agent session is closed")]
    Closed,
    /// The agent needs a sign-in first (ACP error `-32000`); carries the methods its `initialize` announced.
    #[error("sign-in required")]
    AuthRequired(Vec<dirigent_types::AuthMethodView>),
    /// The input cannot be sent to this agent (`"images"`: no image support; `"binary file"`: a text attachment
    /// that is not UTF-8). Nothing was sent.
    #[error("not supported by this agent: {0}")]
    Unsupported(String),
    /// A control change was refused: the id or value is not offered, or the agent said no. Nothing was changed.
    #[error("control change rejected: {0}")]
    Rejected(String),
    /// The agent answered a `dirigent/ping` health probe with an error.
    #[error("unknown command: {0}")]
    UnknownCommand(String),
}
