//! HTTP error type: maps protocol error codes to status codes and builds the JSON error body.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_protocol::api::{ApiError, ErrorCode};

/// An error that becomes a JSON response with the status documented on each [`ErrorCode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpError(pub ApiError);

impl HttpError {
    /// Builds an error from a code and a message that is safe to show. The message must never contain secrets.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self(ApiError { code, message: message.into() })
    }

    /// Shorthand for [`ErrorCode::Internal`] with a fixed message; the underlying cause is logged, not returned.
    #[must_use]
    pub fn internal() -> Self {
        Self::new(ErrorCode::Internal, "internal error")
    }

    /// The HTTP status for this error's code.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        status_for(self.0.code)
    }
}

/// HTTP status of each [`ErrorCode`], as documented in `dirigent-protocol`.
#[must_use]
pub fn status_for(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
        ErrorCode::Forbidden => StatusCode::FORBIDDEN,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::BadRequest => StatusCode::BAD_REQUEST,
        ErrorCode::Conflict => StatusCode::CONFLICT,
        ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::AgentUnavailable => StatusCode::BAD_GATEWAY,
        ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorCode::Unsupported => StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::AgentAuthRequired => StatusCode::FAILED_DEPENDENCY,
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        (self.status(), Json(self.0)).into_response()
    }
}

impl From<dirigent_store::StoreError> for HttpError {
    fn from(err: dirigent_store::StoreError) -> Self {
        match err {
            dirigent_store::StoreError::SessionNotFound(_) => {
                Self::new(ErrorCode::NotFound, "session not found")
            }
            other => {
                tracing::error!(error = %other, "store operation failed");
                Self::internal()
            }
        }
    }
}
