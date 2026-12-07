//! Routes of the skills service (P4 PB19): list, install from a local directory, remove, adopt and backup of skill packs.
//!
//! Every mutating handler checks the CSRF header against the session token, as the canvas routes do. Errors map to
//! fixed messages; no path or store text reaches a response. Installs use the agent name from the pack manifest, so
//! files land under `DIRIGENT_HOME/agents/<agent>/skills`.

use std::path::{Path, PathBuf};

use axum::extract::{Extension, Path as AxPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use dirigent_drivers::skills::{Index, PackError, PackManifest, adopt, backup, install_for, remove};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_store::AuthSession;
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::auth::constant_time_eq;

/// One installed pack as the list shows it.
#[derive(Debug, Serialize)]
pub struct PackView {
    /// Index key `agent:name`; the id used by the `DELETE` and `backup` routes.
    pub id: String,
    /// Pack name.
    pub name: String,
    /// Pack version.
    pub version: String,
    /// Agent the pack is installed for.
    pub agent: String,
    /// Number of files the pack wrote.
    pub files: usize,
}

/// Response of `GET skills/packs`.
#[derive(Debug, Serialize)]
pub struct PacksResponse {
    /// Installed packs, sorted by id.
    pub packs: Vec<PackView>,
}

/// Body of `POST skills/packs`: a local directory that holds `pack.toml`.
#[derive(Debug, Deserialize)]
pub struct InstallRequest {
    /// Absolute path of the pack directory on the server's disk.
    pub path: String,
    /// The agent to install for. Required for a pack written for `any`; a pack written for one agent installs only
    /// for that agent (`None` means the manifest's own agent).
    #[serde(default)]
    pub agent: Option<String>,
}

/// Body of `POST skills/adopt`: an existing skill's files, relative to `DIRIGENT_HOME`.
#[derive(Debug, Deserialize)]
pub struct AdoptRequest {
    /// Agent the skill belongs to.
    pub agent: String,
    /// Name to record the skill under.
    pub name: String,
    /// Version to record.
    pub version: String,
    /// Relative paths of the skill's files.
    pub files: Vec<String>,
}

/// Response of a successful backup.
#[derive(Debug, Serialize)]
pub struct BackupResponse {
    /// File name of the written archive under `backups/skills/`.
    pub file: String,
}

/// An error on the wire: a status, a stable code and a fixed message.
#[derive(Debug, Serialize)]
pub struct SkillsHttpError {
    /// Stable machine-readable category.
    code: &'static str,
    /// Text the UI can show.
    message: &'static str,
    /// The HTTP status; not part of the body.
    #[serde(skip)]
    status: StatusCode,
}

impl IntoResponse for SkillsHttpError {
    fn into_response(self) -> Response {
        let status = self.status;
        (status, Json(self)).into_response()
    }
}

/// Builds an error from its parts.
fn err(status: StatusCode, code: &'static str, message: &'static str) -> SkillsHttpError {
    SkillsHttpError { code, message, status }
}

/// Maps a pack error to a fixed status and message. The cause is logged, never returned.
fn from_pack(error: &PackError) -> SkillsHttpError {
    match error {
        PackError::Conflict { .. } => err(StatusCode::CONFLICT, "conflict", "a file or pack already exists"),
        PackError::NotInstalled { .. } => err(StatusCode::NOT_FOUND, "not_found", "skill pack not found"),
        PackError::SymlinkRefused { .. } => {
            err(StatusCode::UNPROCESSABLE_ENTITY, "symlink_refused", "a symbolic link is not allowed here")
        }
        PackError::Io(_) | PackError::InvalidIndex(_) => {
            tracing::error!(error = %error, "skill pack operation failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error")
        }
        _ => err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_pack", "the skill pack is not valid"),
    }
}

/// CSRF check of a mutating handler: the header must equal the session token, compared in constant time.
fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), SkillsHttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(err(StatusCode::FORBIDDEN, "forbidden", "missing or invalid CSRF token"))
    }
}

/// Skill root of an agent under the data directory.
fn skill_root(home: &Path, agent: &str) -> PathBuf {
    home.join("agents").join(agent).join("skills")
}

/// Runs a blocking pack operation off the async runtime.
async fn blocking<T, F>(f: F) -> Result<T, SkillsHttpError>
where
    F: FnOnce() -> Result<T, PackError> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(from_pack(&error)),
        Err(join) => {
            tracing::error!(error = %join, "skill pack task failed");
            Err(err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error"))
        }
    }
}

/// `GET skills/packs`: every installed pack.
async fn list_packs(State(state): State<AppState>) -> Result<Json<PacksResponse>, SkillsHttpError> {
    let home = state.config.data_dir.clone();
    let index = blocking(move || Index::load(&home)).await?;
    let packs = index
        .packs
        .iter()
        .map(|(key, entry)| PackView {
            id: key.clone(),
            name: key.rsplit(':').next().unwrap_or(key).to_owned(),
            version: entry.version.clone(),
            agent: entry.agent.clone(),
            files: entry.files.len(),
        })
        .collect();
    Ok(Json(PacksResponse { packs }))
}

/// `POST skills/packs`: installs the pack in the given local directory.
async fn install_pack(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(body): Json<InstallRequest>,
) -> Result<(StatusCode, Json<PackView>), SkillsHttpError> {
    check_csrf(&headers, &auth)?;
    let home = state.config.data_dir.clone();
    let pack_dir = PathBuf::from(body.path);
    let target = body.agent;
    let (manifest_name, entry) = blocking(move || {
        let pack = PackManifest::load(&pack_dir)?;
        let agent = target.unwrap_or_else(|| pack.manifest.agent.clone());
        let root = skill_root(&home, &agent);
        let entry = install_for(&home, &agent, &root, &pack_dir)?;
        Ok((pack.manifest.name, entry))
    })
    .await?;
    let view = PackView {
        id: format!("{}:{manifest_name}", entry.agent),
        name: manifest_name,
        version: entry.version.clone(),
        agent: entry.agent.clone(),
        files: entry.files.len(),
    };
    Ok((StatusCode::CREATED, Json(view)))
}

/// `DELETE skills/packs/{id}`: removes exactly the files the index lists for the pack.
async fn remove_pack(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    AxPath(id): AxPath<String>,
) -> Result<StatusCode, SkillsHttpError> {
    check_csrf(&headers, &auth)?;
    let home = state.config.data_dir.clone();
    blocking(move || remove(&home, &id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST skills/adopt`: records existing skill files in the index without moving them.
async fn adopt_files(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(body): Json<AdoptRequest>,
) -> Result<StatusCode, SkillsHttpError> {
    check_csrf(&headers, &auth)?;
    let home = state.config.data_dir.clone();
    blocking(move || adopt(&home, &body.agent, &body.name, &body.version, &body.files)).await?;
    Ok(StatusCode::CREATED)
}

/// `POST skills/packs/{id}/backup`: writes a tar of the installed pack under `backups/skills/`.
async fn backup_pack(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    AxPath(id): AxPath<String>,
) -> Result<Json<BackupResponse>, SkillsHttpError> {
    check_csrf(&headers, &auth)?;
    let home = state.config.data_dir.clone();
    let path = blocking(move || backup(&home, &id)).await?;
    let file = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok(Json(BackupResponse { file }))
}

/// The routes of this service.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::SKILLS_PACKS, get(list_packs).post(install_pack))
        .route(routes::SKILLS_PACK, delete(remove_pack))
        .route(routes::SKILLS_ADOPT, post(adopt_files))
        .route(routes::SKILLS_PACK_BACKUP, post(backup_pack))
}
