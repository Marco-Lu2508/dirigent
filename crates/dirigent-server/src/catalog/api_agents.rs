//! HTTP handlers of the `agents/*` catalog routes: validate, add, update, remove, install, uninstall, pin, updates
//! and preflight. Every handler goes through the session guard (cookie, Origin, CSRF) because the router is merged
//! into the guarded router in `app.rs`.

use axum::Json;
use axum::extract::State;
use dirigent_protocol::api::{
    Ack, AddAgentRequest, AgentRef, ErrorCode, InstallRequest, JobRef, PinRequest, PreflightRequest,
    UninstallRequest, UpdateAgentRequest, UpdatesRequest, UpdatesResponse, ValidateResponse,
};
use dirigent_types::{AgentId, AgentStatus, CatalogEntry, InstallSpec, PreflightLevel};

use super::api_catalog::service;
use crate::app::AppState;
use crate::error::HttpError;

/// The longest command line an agent may be added with (the route's body limit is 64 KB).
pub const COMMAND_LINE_LIMIT: usize = 4 * 1024;

/// The distribution JSON limit, checked on the serialized size.
pub const DISTRIBUTION_LIMIT: usize = 64 * 1024;

/// Refuses an add request whose command line or distribution JSON is over its limit.
fn check_add_size(req: &AddAgentRequest) -> Result<(), HttpError> {
    match req {
        AddAgentRequest::Command { command_line, .. } if command_line.len() > COMMAND_LINE_LIMIT => {
            Err(HttpError::new(
                ErrorCode::BadRequest,
                format!("the command line is over {COMMAND_LINE_LIMIT} bytes"),
            ))
        }
        AddAgentRequest::Distribution { distribution, .. } => {
            let size = serde_json::to_vec(distribution).map_or(usize::MAX, |v| v.len());
            if size > DISTRIBUTION_LIMIT {
                Err(HttpError::new(
                    ErrorCode::BadRequest,
                    format!("the distribution JSON is over {DISTRIBUTION_LIMIT} bytes"),
                ))
            } else {
                Ok(())
            }
        }
        _ => Ok(()),
    }
}

/// `POST /api/v1/agents/validate`: lints an agent to add without saving it.
///
/// # Errors
///
/// `Unsupported` without a catalog, `BadRequest` for an oversized body.
pub async fn validate(
    State(state): State<AppState>,
    Json(req): Json<AddAgentRequest>,
) -> Result<Json<ValidateResponse>, HttpError> {
    let catalog = service(&state)?;
    check_add_size(&req)?;
    Ok(Json(catalog.validate(&req)))
}

/// `POST /api/v1/agents/add`: adds a registry, distribution or command agent.
///
/// # Errors
///
/// `Forbidden` when `agents.allow_custom` is off for a custom agent, `NotFound` for an unknown registry agent,
/// `BadRequest` for a rule violation or a taken name.
pub async fn add(
    State(state): State<AppState>,
    Json(req): Json<AddAgentRequest>,
) -> Result<Json<CatalogEntry>, HttpError> {
    let catalog = service(&state)?;
    check_add_size(&req)?;
    Ok(Json(catalog.add(&req)?))
}

/// `POST /api/v1/agents/update`: changes overrides. Secret values are stored and never returned.
///
/// # Errors
///
/// `NotFound` for an unknown agent, `BadRequest` for a bad secret name or a rename of a built-in.
pub async fn update(
    State(state): State<AppState>,
    Json(req): Json<UpdateAgentRequest>,
) -> Result<Json<CatalogEntry>, HttpError> {
    Ok(Json(service(&state)?.update(req)?))
}

/// `POST /api/v1/agents/remove`: removes an added agent; built-ins are only disabled.
///
/// # Errors
///
/// `NotFound` for an unknown agent.
pub async fn remove(
    State(state): State<AppState>,
    Json(req): Json<AgentRef>,
) -> Result<Json<Ack>, HttpError> {
    service(&state)?.remove(&req.agent_id)?;
    Ok(Json(Ack::OK))
}

/// Refuses an install whose method has confirmation text unless the request echoes it back.
fn check_confirm(
    entry: &CatalogEntry,
    method: Option<dirigent_types::InstallMethod>,
    given: Option<&str>,
) -> Result<(), HttpError> {
    let wanted = entry.spec.install.iter().find_map(|spec| {
        let (kind, text) = match spec {
            InstallSpec::Npm(npm) => (dirigent_types::InstallMethod::Npm, npm.confirm.as_deref()),
            InstallSpec::Script(script) => (dirigent_types::InstallMethod::Script, script.confirm.as_deref()),
            _ => return None,
        };
        (method.is_none() || method == Some(kind)).then_some(text).flatten()
    });
    match wanted {
        Some(text) if given != Some(text) => Err(HttpError::new(
            ErrorCode::BadRequest,
            format!("this install needs confirmation; send confirm equal to: {text}"),
        )),
        _ => Ok(()),
    }
}

/// `POST /api/v1/agents/install`: starts an install job and answers with its id.
///
/// Latest-only: the installer takes the version from the agent's spec, so `InstallRequest.version` is not applied
/// yet (known gap from CAT-13). A client cannot pick an older version through this route.
///
/// # Errors
///
/// `NotFound` for an unknown agent, `Conflict` for a disabled one, `BadRequest` when the method needs a confirmation
/// text that the request did not echo back.
pub async fn install(
    State(state): State<AppState>,
    Json(req): Json<InstallRequest>,
) -> Result<Json<JobRef>, HttpError> {
    let catalog = service(&state)?;
    let entry = catalog.entry(&req.agent_id).map_err(|_| not_found(&req.agent_id))?;
    check_confirm(&entry, req.method, req.confirm.as_deref())?;
    let view = catalog.install(req)?;
    Ok(Json(JobRef { job_id: view.job_id }))
}

fn not_found(id: &AgentId) -> HttpError {
    HttpError::new(ErrorCode::NotFound, format!("agent not found: {id}"))
}

/// `POST /api/v1/agents/uninstall`: removes one version, or every inactive one.
///
/// # Errors
///
/// `NotFound` for an unknown agent or version, `Conflict` for the only active version or a busy agent.
pub async fn uninstall(
    State(state): State<AppState>,
    Json(req): Json<UninstallRequest>,
) -> Result<Json<Ack>, HttpError> {
    service(&state)?.uninstall(req).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/agents/pin`: pins a version, or removes the pin.
///
/// # Errors
///
/// `NotFound` for an unknown agent.
pub async fn pin(
    State(state): State<AppState>,
    Json(req): Json<PinRequest>,
) -> Result<Json<CatalogEntry>, HttpError> {
    Ok(Json(service(&state)?.pin(req)?))
}

/// `POST /api/v1/agents/updates`: looks for newer versions of installed agents.
///
/// # Errors
///
/// `Unsupported` when the app has no catalog.
pub async fn updates(
    State(state): State<AppState>,
    Json(req): Json<UpdatesRequest>,
) -> Result<Json<UpdatesResponse>, HttpError> {
    Ok(Json(service(&state)?.updates(req).await))
}

/// `POST /api/v1/agents/preflight`: runs a health check up to the requested level.
///
/// # Errors
///
/// `NotFound` for an unknown agent.
pub async fn preflight(
    State(state): State<AppState>,
    Json(req): Json<PreflightRequest>,
) -> Result<Json<AgentStatus>, HttpError> {
    let level: PreflightLevel = req.level;
    Ok(Json(service(&state)?.preflight(&req.agent_id, level).await?))
}
