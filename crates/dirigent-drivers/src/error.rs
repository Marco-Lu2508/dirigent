//! Errors of drivers.

use dirigent_types::AuthMethodView;

/// Errors of drivers. The server maps each to one `ErrorCode`: `NotFound`, `Spawn`, `Protocol` and `Exited` to
/// `agent_unavailable` (502); `Busy` and `NoActiveTurn` to `conflict` (409); `Closed` to `not_found` (404);
/// `Unsupported` to `unsupported` (422); `Rejected` to `bad_request` (400); `AuthRequired` to
/// `agent_auth_required` (424).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DriverError {
    /// The agent's executable could not be found.
    #[error("agent executable not found: {0}")]
    NotFound(String),
    /// The agent process could not be started or initialised.
    #[error("agent failed to start: {0}")]
    Spawn(String),
    /// The agent violated its protocol.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The agent process exited.
    #[error("agent exited: {0}")]
    Exited(String),
    /// A turn is already running.
    #[error("a turn is already running")]
    Busy,
    /// The session is closed.
    #[error("session closed")]
    Closed,
    /// The agent or its driver lacks the capability; the text names the feature in words that complete the
    /// sentence "this agent does not support ..." ("steering", "a session roster").
    #[error("not supported: {0}")]
    Unsupported(String),
    /// The command needs a running turn and none is running (steer, abort).
    #[error("no turn is running")]
    NoActiveTurn,
    /// The agent refused the request (an unknown model, a value out of range); the text says why.
    #[error("the agent refused: {0}")]
    Rejected(String),
    /// No pending permission request has this id, or the chosen option is not one it offered; the text says
    /// which. Nothing was answered, so the caller can tell the user instead of believing an answer landed.
    #[error("unknown permission request: {0}")]
    UnknownPermission(String),
    /// The agent needs a sign-in before it can do this.
    #[error("sign-in required")]
    AuthRequired {
        /// Sign-in methods the agent announced; may be empty.
        methods: Vec<AuthMethodView>,
        /// The provider that needs credentials, when the agent names one.
        provider: Option<String>,
    },
}
