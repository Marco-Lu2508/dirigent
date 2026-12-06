//! Error type of the forge clients. No variant carries a token or a response body: the messages are safe to show and
//! to log.

use thiserror::Error;

/// Failure of a forge request or of a check on a forge address.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ForgeError {
    /// The forge rejected the token (HTTP 401).
    #[error("the forge rejected the token")]
    Unauthorized,
    /// The item or repository does not exist, or is not visible to the token (HTTP 404).
    #[error("not found on the forge")]
    NotFound,
    /// The forge is rate limiting requests (HTTP 429).
    #[error("rate limited by the forge")]
    RateLimited {
        /// Seconds the forge asked to wait, when it said so.
        retry_after_secs: Option<u64>,
    },
    /// The token may not perform this action (HTTP 403).
    #[error("the token may not perform this action")]
    Forbidden,
    /// The action conflicts with the current state of the item (HTTP 409 or 422 on merge).
    #[error("the action conflicts with the current state of the item")]
    Conflict,
    /// Any other HTTP status the client does not map.
    #[error("the forge answered with HTTP status {status}")]
    Unexpected {
        /// The HTTP status code.
        status: u16,
    },
    /// The connection failed or timed out. The cause is not kept: it can contain the URL.
    #[error("could not reach the forge")]
    Transport,
    /// A response field is missing or has the wrong type.
    #[error("the forge response has a malformed field: {field}")]
    Malformed {
        /// Name of the field in the mapping.
        field: &'static str,
    },
    /// The base URL resolves to a blocked address (loopback, private or metadata range) without an allow entry.
    #[error("the forge address is blocked")]
    BlockedAddress,
    /// The base URL uses a scheme other than `https`, and the loopback exception does not apply.
    #[error("the forge address must use https")]
    InsecureScheme,
    /// A list call reached the configured page limit before the forge ran out of pages.
    #[error("the list has more pages than the configured limit")]
    TooManyPages,
}

impl ForgeError {
    /// Maps an HTTP status of a failed response to an error.
    ///
    /// The response body is accepted so that call sites cannot forget it, but it is never stored and never shown:
    /// it can contain echoed credentials or private text.
    #[must_use]
    pub fn from_response(status: u16, retry_after_secs: Option<u64>, _body: &str) -> Self {
        match status {
            401 => Self::Unauthorized,
            403 => Self::Forbidden,
            404 => Self::NotFound,
            409 => Self::Conflict,
            429 => Self::RateLimited { retry_after_secs },
            other => Self::Unexpected { status: other },
        }
    }
}
