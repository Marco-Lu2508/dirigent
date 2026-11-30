//! Error bodies: the machine-readable category and the message every non-2xx response carries.

use serde::{Deserialize, Serialize};

/// Machine-readable error category. Each code has one HTTP status, given by [`ErrorCode::http_status`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Not paired or the session cookie expired (HTTP 401).
    Unauthorized,
    /// CSRF token missing or wrong, origin not allowed, or a feature switched off by the operator (HTTP 403).
    Forbidden,
    /// Unknown session, agent, item or request (HTTP 404).
    NotFound,
    /// Malformed or invalid request, including a value the agent refused (HTTP 400).
    BadRequest,
    /// The request conflicts with current state, for example a prompt while a turn runs or a stale id (HTTP 409).
    Conflict,
    /// Too many attempts (HTTP 429).
    RateLimited,
    /// The agent could not be started, crashed, or its service is unreachable (HTTP 502).
    AgentUnavailable,
    /// Anything else (HTTP 500).
    Internal,
    /// The agent lacks the capability the request needs; the message says which, in a sentence the UI shows
    /// (HTTP 422). Only for missing capabilities, never for invalid input.
    Unsupported,
    /// The agent needs a sign-in first; the message names the agent and the UI opens its sign-in panel
    /// (HTTP 424).
    AgentAuthRequired,
}

impl ErrorCode {
    /// The HTTP status code that goes with this category.
    #[must_use]
    pub fn http_status(self) -> u16 {
        match self {
            Self::BadRequest => 400,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::Conflict => 409,
            Self::Unsupported => 422,
            Self::AgentAuthRequired => 424,
            Self::RateLimited => 429,
            Self::Internal => 500,
            Self::AgentUnavailable => 502,
        }
    }
}

/// Error body returned with every non-2xx response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// Category.
    pub code: ErrorCode,
    /// Human-readable message, safe to show; never contains secrets.
    pub message: String,
}
