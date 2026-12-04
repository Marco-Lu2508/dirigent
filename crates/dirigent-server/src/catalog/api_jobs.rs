//! HTTP handlers of `jobs/list` and `jobs/cancel`.

use axum::Json;
use axum::extract::State;
use dirigent_protocol::api::{Ack, ErrorCode, JobRef, JobsResponse};
use serde_json::Value;

use super::api_catalog::service;
use crate::app::AppState;
use crate::error::HttpError;

/// `POST /api/v1/jobs/list`: running and recent install jobs.
///
/// # Errors
///
/// `Unsupported` when the app has no catalog.
pub async fn list(
    State(state): State<AppState>,
    Json(_body): Json<Value>,
) -> Result<Json<JobsResponse>, HttpError> {
    Ok(Json(JobsResponse { jobs: service(&state)?.jobs().list() }))
}

/// `POST /api/v1/jobs/cancel`: stops a running or queued job.
///
/// # Errors
///
/// `NotFound` when no running or queued job has that id.
pub async fn cancel(State(state): State<AppState>, Json(req): Json<JobRef>) -> Result<Json<Ack>, HttpError> {
    if service(&state)?.cancel_job(&req.job_id) {
        Ok(Json(Ack::OK))
    } else {
        Err(HttpError::new(ErrorCode::NotFound, format!("job not found: {}", req.job_id)))
    }
}
