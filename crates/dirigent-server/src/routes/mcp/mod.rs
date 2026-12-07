//! Routes of the MCP service (P4 PB17, D15): scan the agents' MCP configs, add a server (pending until confirmed),
//! confirm (start the server, write the agent config) and remove (stop it, rewrite the config atomically).
//!
//! Secrets are `secret://` references everywhere except one place: [`confirm_server`] resolves them through the
//! server's [`StoreResolver`] at spawn time, and the value lives only in the child's environment. Invalid input
//! answers 422 `invalid_input` (the PB17 spec decides; the protocol reserves 422 for `unsupported`).

mod error;
mod secrets;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use axum::extract::{Extension, Path as AxPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use dirigent_drivers::mcp::{
    Entry, Index, McpError, McpProcess, NewServer, Preview, SpawnOptions, Status, add_entry, preview,
    remove_entry, scan, spawn,
};
use dirigent_history::SourceEnv;
use dirigent_protocol::api::Ack;
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::{McpScanHit, McpServer, McpTransport};
use serde::Serialize;

use self::error::{McpHttpError, check_csrf};
pub use self::secrets::{SECRET_SCOPE, StoreResolver};
use crate::app::AppState;

/// The most MCP servers that run at once.
const MAX_RUNNING: usize = 16;

/// State of the MCP routes: one lock for every index and config edit, and the running servers by entry id.
#[derive(Default)]
pub(crate) struct McpState {
    edit: tokio::sync::Mutex<()>,
    running: Mutex<HashMap<String, McpProcess>>,
}

/// One managed server as the list shows it.
#[derive(Debug, Serialize)]
pub struct ServerView {
    /// Id for the confirm and remove routes.
    pub id: String,
    /// Agent whose config holds (or will hold) the entry.
    pub agent: String,
    /// `pending` or `confirmed`.
    pub status: Status,
    /// The exact command line, working directory and variable names.
    pub preview: Preview,
    /// The entry; references only.
    pub server: McpServer,
}

/// Why a config file was not scanned.
#[derive(Debug, Serialize)]
pub struct SkippedFile {
    /// The agent.
    pub agent: String,
    /// A fixed reason text.
    pub reason: String,
}

/// Response of `GET mcp/servers`.
#[derive(Debug, Serialize)]
pub struct ListResponse {
    /// Servers found in the agents' own config files.
    pub scanned: Vec<McpScanHit>,
    /// Servers Dirigent manages.
    pub servers: Vec<ServerView>,
    /// Config files that were skipped.
    pub skipped: Vec<SkippedFile>,
}

/// Response of `POST mcp/servers`.
#[derive(Debug, Serialize)]
pub struct AddResponse {
    /// Id for the confirm and remove routes.
    pub id: String,
    /// Always `pending`.
    pub status: Status,
    /// What the user confirms.
    pub preview: Preview,
}

fn view(entry: &Entry) -> ServerView {
    ServerView {
        id: entry.id.clone(),
        agent: entry.agent.clone(),
        status: entry.status,
        preview: preview(&entry.server),
        server: entry.server.clone(),
    }
}

/// The home directory the agents' configs are read from: the configured history environment, else the process's.
fn home_of(state: &AppState) -> Result<PathBuf, McpHttpError> {
    let env = state.config.history_env.clone().unwrap_or_else(SourceEnv::from_process);
    env.home().map(PathBuf::from).ok_or_else(|| McpHttpError::invalid("no home directory is known"))
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, McpError> + Send + 'static,
) -> Result<T, McpHttpError> {
    match tokio::task::spawn_blocking(job).await {
        Ok(result) => result.map_err(McpHttpError::from),
        Err(join) => {
            tracing::error!(error = %join, "MCP task failed");
            Err(McpHttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error"))
        }
    }
}

/// `GET mcp/servers`: the scan of the agents' configs and the managed servers.
async fn list_servers(State(state): State<AppState>) -> Result<Json<ListResponse>, McpHttpError> {
    let (home, data) = (home_of(&state)?, state.config.data_dir.clone());
    let (found, index) = blocking(move || Ok((scan(&home), Index::load(&data)?))).await?;
    Ok(Json(ListResponse {
        scanned: found.hits,
        servers: index.servers.iter().map(view).collect(),
        skipped: found.skipped.into_iter().map(|(agent, reason)| SkippedFile { agent, reason }).collect(),
    }))
}

/// `POST mcp/servers`: validates the request and stores a pending entry with its preview.
async fn add_server(
    State(state): State<AppState>,
    Extension(mcp): Extension<Arc<McpState>>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<AddResponse>), McpHttpError> {
    check_csrf(&headers, &auth)?;
    // The body is parsed here so that a parse error never carries text of the request into the response.
    let request: NewServer = serde_json::from_slice(&body)
        .map_err(|_| McpHttpError::invalid("the request body is not a valid MCP server"))?;
    let agent = request.agent.clone();
    let server = request.into_server()?;
    let (home, data) = (home_of(&state)?, state.config.data_dir.clone());
    let _edit = mcp.edit.lock().await;
    let id = format!("mcp-{}", uuid::Uuid::new_v4().simple());
    let entry = Entry { id: id.clone(), agent, status: Status::Pending, server };
    let kept = entry.clone();
    blocking(move || {
        if scan(&home).hits.iter().any(|hit| hit.agent == kept.agent && hit.server.name == kept.server.name) {
            return Err(McpError::Duplicate);
        }
        let mut index = Index::load(&data)?;
        index.insert(kept)?;
        index.save(&data)
    })
    .await?;
    tracing::info!(target: "audit", op = "mcp.add", id = %id, name = %entry.server.name, agent = %entry.agent, "mcp server added (pending)");
    let response = AddResponse { id, status: Status::Pending, preview: preview(&entry.server) };
    Ok((StatusCode::CREATED, Json(response)))
}

/// `POST mcp/servers/{id}/confirm`: starts a stdio server (secrets resolved now), then writes the agent config.
async fn confirm_server(
    State(state): State<AppState>,
    Extension(mcp): Extension<Arc<McpState>>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    AxPath(id): AxPath<String>,
) -> Result<Json<Ack>, McpHttpError> {
    check_csrf(&headers, &auth)?;
    let (home, data) = (home_of(&state)?, state.config.data_dir.clone());
    let _edit = mcp.edit.lock().await;
    let data_for_load = data.clone();
    let mut index = blocking(move || Index::load(&data_for_load)).await?;
    let entry = index.get(&id).cloned().ok_or(McpError::NotFound)?;
    if entry.status == Status::Confirmed {
        return Err(McpHttpError::new(StatusCode::CONFLICT, "conflict", "the server is already confirmed"));
    }
    let process = if matches!(entry.server.transport, McpTransport::Stdio { .. }) {
        if mcp.running.lock().unwrap_or_else(PoisonError::into_inner).len() >= MAX_RUNNING {
            return Err(McpHttpError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "too many running servers",
            ));
        }
        let data_for_store = data.clone();
        let resolver = blocking(move || StoreResolver::open(&data_for_store)).await?;
        let options = SpawnOptions {
            parent_env: std::env::vars_os().collect(),
            default_cwd: state.config.default_cwd.clone(),
            allow_privileged: false,
        };
        Some(spawn(&entry.server, &resolver, &options).await?)
    } else {
        None
    };
    let (agent, server) = (entry.agent.clone(), entry.server.clone());
    if let Err(error) = blocking(move || add_entry(&home, &agent, &server)).await {
        if let Some(process) = process {
            process.stop().await;
        }
        return Err(error);
    }
    if let Some(process) = process {
        mcp.running.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), process);
    }
    for kept in &mut index.servers {
        if kept.id == id {
            kept.status = Status::Confirmed;
        }
    }
    blocking(move || index.save(&data)).await?;
    tracing::info!(target: "audit", op = "mcp.confirm", id = %id, name = %entry.server.name, agent = %entry.agent, "mcp server confirmed");
    Ok(Json(Ack { ok: true }))
}

/// `DELETE mcp/servers/{id}`: stops the server, removes its entry from the agent config atomically and from the index.
async fn remove_server(
    State(state): State<AppState>,
    Extension(mcp): Extension<Arc<McpState>>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    AxPath(id): AxPath<String>,
) -> Result<StatusCode, McpHttpError> {
    check_csrf(&headers, &auth)?;
    let (home, data) = (home_of(&state)?, state.config.data_dir.clone());
    let _edit = mcp.edit.lock().await;
    let data_for_load = data.clone();
    let mut index = blocking(move || Index::load(&data_for_load)).await?;
    let entry = index.take(&id).ok_or(McpError::NotFound)?;
    let process = mcp.running.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    if let Some(process) = process {
        process.stop().await;
    }
    let (agent, name, status) = (entry.agent.clone(), entry.server.name.clone(), entry.status);
    blocking(move || {
        if status == Status::Confirmed {
            match remove_entry(&home, &agent, &name) {
                Ok(()) | Err(McpError::NotFound) => {}
                Err(error) => return Err(error),
            }
        }
        index.save(&data)
    })
    .await?;
    tracing::info!(target: "audit", op = "mcp.remove", id = %id, name = %entry.server.name, agent = %entry.agent, "mcp server removed");
    Ok(StatusCode::NO_CONTENT)
}

/// The routes of this service.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::MCP_SERVERS, get(list_servers).post(add_server))
        .route(routes::MCP_SERVER, delete(remove_server))
        .route(routes::MCP_CONFIRM, post(confirm_server))
        .layer(Extension(Arc::new(McpState::default())))
}
