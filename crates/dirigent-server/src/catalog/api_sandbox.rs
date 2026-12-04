//! Sandbox routes: the endpoint and containers, the mount round trip, and stopping a workspace's container.

use std::path::Path;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::{Ack, ErrorCode, SandboxContainer, SandboxStatus, WorkspaceRef};
use dirigent_protocol::routes;
use dirigent_types::{CheckItem, CheckStatus};

use super::sandbox::SandboxHub;
use crate::app::AppState;
use crate::error::HttpError;

/// The routes of this module.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::SANDBOX_STATUS, post(status))
        .route(routes::SANDBOX_CHECK, post(check))
        .route(routes::SANDBOX_STOP, post(stop))
}

fn hub(state: &AppState) -> Result<&std::sync::Arc<SandboxHub>, HttpError> {
    state.sandbox.as_ref().ok_or_else(|| HttpError::new(ErrorCode::Unsupported, "this server has no sandbox"))
}

fn item(ok: bool, message: impl Into<String>) -> CheckItem {
    let status = if ok { CheckStatus::Pass } else { CheckStatus::Fail };
    CheckItem { id: "sandbox".to_owned(), status, message: message.into(), fix: None }
}

fn containers(hub: &SandboxHub) -> Vec<SandboxContainer> {
    hub.existing().map_or_else(Vec::new, |runtime| {
        runtime
            .containers()
            .into_iter()
            .map(|c| SandboxContainer {
                name: c.name,
                workspace: c.workspace.display().to_string(),
                sessions: c.busy,
                idle_secs: c.idle_secs,
            })
            .collect()
    })
}

/// `POST /api/v1/sandbox/status`: whether sandboxing is on, whether the endpoint is usable, and the containers.
///
/// # Errors
///
/// `Unsupported` for a server without a sandbox.
pub async fn status(State(state): State<AppState>) -> Result<Json<SandboxStatus>, HttpError> {
    let hub = hub(&state)?;
    let (endpoint_ok, checks) = match hub.runtime() {
        Ok(_) => (true, Vec::new()),
        Err(err) => (false, vec![item(false, err.to_string())]),
    };
    Ok(Json(SandboxStatus { enabled: hub.enabled(), endpoint_ok, checks, containers: containers(hub) }))
}

/// `POST /api/v1/sandbox/check`: applies the mount rules to the default workspace and proves that the container
/// sees a file written there.
///
/// # Errors
///
/// `Unsupported` for a server without a sandbox.
pub async fn check(State(state): State<AppState>) -> Result<Json<SandboxStatus>, HttpError> {
    let hub = hub(&state)?;
    let runtime = match hub.runtime() {
        Ok(runtime) => runtime,
        Err(err) => {
            let checks = vec![item(false, err.to_string())];
            return Ok(Json(SandboxStatus {
                enabled: hub.enabled(),
                endpoint_ok: false,
                checks,
                containers: Vec::new(),
            }));
        }
    };
    let dir = state.config.default_cwd.clone();
    let mut checks: Vec<CheckItem> = runtime
        .check(&dir)
        .into_iter()
        .map(|c| {
            item(c.ok, format!("{}{}", c.name, c.fix.map_or_else(String::new, |fix| format!(": {fix}"))))
        })
        .collect();
    if checks.iter().all(|c| c.status == CheckStatus::Pass) {
        checks.push(round_trip(&*runtime, &dir).await);
    }
    Ok(Json(SandboxStatus { enabled: hub.enabled(), endpoint_ok: true, checks, containers: containers(hub) }))
}

/// Writes a file in `dir` and asks the container to read it back.
async fn round_trip(runtime: &dyn super::sandbox::SandboxRuntime, dir: &Path) -> CheckItem {
    let token = uuid::Uuid::now_v7().to_string();
    let file = dir.join(format!(".dirigent-sandbox-check-{token}"));
    if let Err(err) = tokio::fs::write(&file, &token).await {
        return item(false, format!("could not write a probe file in {}: {err}", dir.display()));
    }
    let read = runtime.read_file(dir, &file).await;
    let _ = tokio::fs::remove_file(&file).await;
    match read {
        Ok(text) if text.trim() == token => item(true, "the container sees the workspace files"),
        Ok(_) => item(
            false,
            format!("the container does not see {}: mount the workspace at the same path", dir.display()),
        ),
        Err(err) => item(false, format!("the container could not be asked: {err}")),
    }
}

/// `POST /api/v1/sandbox/stop`: stops and removes the workspace's container.
///
/// # Errors
///
/// `NotFound` when Dirigent runs no container for the workspace.
pub async fn stop(
    State(state): State<AppState>,
    Json(req): Json<WorkspaceRef>,
) -> Result<Json<Ack>, HttpError> {
    let hub = hub(&state)?;
    let runtime =
        hub.existing().ok_or_else(|| HttpError::new(ErrorCode::NotFound, "no sandbox container"))?;
    let stopped = runtime
        .stop(Path::new(&req.cwd))
        .await
        .map_err(|err| HttpError::new(ErrorCode::AgentUnavailable, err.to_string()))?;
    if stopped {
        Ok(Json(Ack::OK))
    } else {
        Err(HttpError::new(ErrorCode::NotFound, "no sandbox container for this workspace"))
    }
}
