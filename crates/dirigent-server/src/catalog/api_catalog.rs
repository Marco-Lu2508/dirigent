//! HTTP handlers of `catalog/list`, `catalog/refresh` and `catalog/registry`.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use dirigent_protocol::api::{CatalogResponse, ErrorCode, RegistryListResponse};
use dirigent_types::RegistryInfo;
use serde_json::Value;

use super::CatalogService;
use crate::app::AppState;
use crate::error::HttpError;

/// The catalog service, or `Unsupported` for an app built without one.
pub(crate) fn service(state: &AppState) -> Result<&Arc<CatalogService>, HttpError> {
    state.catalog.as_ref().ok_or_else(|| {
        HttpError::new(ErrorCode::Unsupported, "the agent catalog is not enabled on this server")
    })
}

/// `POST /api/v1/catalog/list`: every entry with status, the registry snapshot and the jobs.
///
/// # Errors
///
/// `Unsupported` when the app has no catalog.
pub async fn list(
    State(state): State<AppState>,
    Json(_body): Json<Value>,
) -> Result<Json<CatalogResponse>, HttpError> {
    let catalog = service(&state)?;
    Ok(Json(CatalogResponse {
        entries: catalog.entries(),
        registry: catalog.registry_list().info,
        jobs: catalog.jobs().list(),
    }))
}

/// `POST /api/v1/catalog/refresh`: refreshes the registry snapshot. Offline answers `Ok` with `offline: true`.
///
/// # Errors
///
/// `Unsupported` when the app has no catalog.
pub async fn refresh(
    State(state): State<AppState>,
    Json(_body): Json<Value>,
) -> Result<Json<RegistryInfo>, HttpError> {
    let catalog = service(&state)?;
    Ok(Json(catalog.refresh_registry().await))
}

/// `POST /api/v1/catalog/registry`: the registry's agents for the add dialog, with whether each runs on this host.
///
/// # Errors
///
/// `Unsupported` when the app has no catalog.
pub async fn registry(
    State(state): State<AppState>,
    Json(_body): Json<Value>,
) -> Result<Json<RegistryListResponse>, HttpError> {
    let catalog = service(&state)?;
    Ok(Json(catalog.registry_list()))
}
