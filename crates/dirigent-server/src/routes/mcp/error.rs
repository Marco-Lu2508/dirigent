//! Errors of the MCP routes: a status, a stable code and a fixed message. No value from a request, no path and no
//! secret ever reaches a message.

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use dirigent_drivers::mcp::McpError;
use dirigent_protocol::CSRF_HEADER;
use dirigent_store::AuthSession;
use serde::Serialize;

use crate::auth::constant_time_eq;

/// An error on the wire.
#[derive(Debug, Serialize)]
pub struct McpHttpError {
    /// Stable machine-readable category.
    code: &'static str,
    /// Text the UI can show.
    message: String,
    /// The HTTP status; not part of the body.
    #[serde(skip)]
    status: StatusCode,
}

impl McpHttpError {
    /// Builds an error from its parts.
    pub(super) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), status }
    }

    /// Invalid input: 422 with the code `invalid_input`. The protocol reserves `unsupported` for 422, but the PB17
    /// spec (tests 3 to 5) decides: bad input answers 422.
    pub(super) fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_input", message)
    }
}

impl IntoResponse for McpHttpError {
    fn into_response(self) -> Response {
        let status = self.status;
        (status, Json(self)).into_response()
    }
}

impl From<McpError> for McpHttpError {
    fn from(error: McpError) -> Self {
        match error {
            McpError::Invalid(text) => Self::invalid(text),
            McpError::Duplicate => Self::new(StatusCode::CONFLICT, "conflict", error.to_string()),
            McpError::NotFound => Self::new(StatusCode::NOT_FOUND, "not_found", error.to_string()),
            McpError::Refused(_) => Self::new(StatusCode::UNPROCESSABLE_ENTITY, "refused", error.to_string()),
            McpError::Config(_) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, "config_unusable", error.to_string())
            }
            McpError::Secret(_) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, "secret_unresolved", error.to_string())
            }
            McpError::Spawn(_) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, "spawn_failed", error.to_string())
            }
            McpError::Io(io) => {
                tracing::error!(kind = %io.kind(), "MCP file operation failed");
                Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error")
            }
        }
    }
}

/// CSRF check of a mutating handler: the header must equal the session token, compared in constant time.
pub(super) fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), McpHttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(McpHttpError::new(StatusCode::FORBIDDEN, "forbidden", "missing or invalid CSRF token"))
    }
}
