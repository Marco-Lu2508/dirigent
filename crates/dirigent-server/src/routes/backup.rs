//! Backup routes of P5 PFP3 (server half): `POST /api/v1/backup` writes an encrypted backup, `.../restore/plan`
//! describes a restore and `.../restore` applies it. The passphrase arrives in the request body, is turned into a
//! secret at once and is never logged, stored or echoed. Restore writes nothing unless `confirm` is true, so the
//! default is a dry run. Backup files live in `<data_dir>/backups` under generated names only.
//!
//! A backup holds a consistent snapshot of the real database (`<data_dir>/dirigent.sqlite3`) plus its manifest —
//! settings, projects and tasks are rows in that database, not JSON files. A confirmed restore snapshots the
//! current database into `<data_dir>/pre-restore/`, verifies the staged snapshot, and swaps it in by one atomic
//! rename. This server process keeps its open database file across the swap, so the apply response carries
//! `restart_required: true`: stop and restart the server (or stop it before restoring) for the restored data to
//! take effect. The pre-restore snapshot path is returned in the response.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use age::secrecy::SecretString;
use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_backup::restore::plan;
use dirigent_backup::{BackupError, Limits, Plan, restore, stage, write_backup};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_types::platform::{BackupReport, BackupScope};
use serde::Deserialize;
use serde_json::json;

use crate::app::AppState;
use crate::error::HttpError;
use crate::files::blocking;

/// Prefix of every generated backup file name.
const NAME_PREFIX: &str = "dirigent-";
/// Suffix of every generated backup file name.
const NAME_SUFFIX: &str = ".dbk";

/// Body of `POST /api/v1/backup`. No `Debug`, so the passphrase cannot end up in a log line.
#[derive(Deserialize)]
struct CreateRequest {
    scopes: Vec<BackupScope>,
    passphrase: String,
}

/// Body of the restore plan and restore routes. `confirm` defaults to false: a dry run.
#[derive(Deserialize)]
struct RestoreRequest {
    file: String,
    passphrase: String,
    #[serde(default)]
    confirm: bool,
}

/// The backup routes. Merged into the guarded router by `routes/mod.rs`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::BACKUP_CREATE, post(create))
        .route(routes::BACKUP_RESTORE_PLAN, post(restore_plan))
        .route(routes::BACKUP_RESTORE, post(restore_apply))
}

/// `POST /api/v1/backup`: writes an encrypted archive of the scopes to a generated file name.
///
/// # Errors
///
/// 400 for an empty scope list or passphrase, 500 when the file cannot be written.
async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreateRequest>,
) -> Result<Json<BackupReport>, HttpError> {
    if req.scopes.is_empty() {
        return Err(HttpError::new(ErrorCode::BadRequest, "choose at least one scope"));
    }
    let secret = passphrase(req.passphrase)?;
    let data_root = state.config.data_dir.clone();
    let dir = backups_dir(&state);
    let out = dir.join(new_name());
    let scopes = req.scopes;
    let report = blocking(move || -> Result<BackupReport, BackupError> {
        std::fs::create_dir_all(&dir)?;
        let result = write_backup(&data_root, &scopes, &secret, &out);
        if result.is_err() {
            // A failed write must not leave a partial archive behind.
            let _ = std::fs::remove_file(&out);
        }
        result
    })
    .await?
    .map_err(backup_error)?;
    Ok(Json(report))
}

/// `POST /api/v1/backup/restore/plan`: authenticates the file and describes the restore. Writes nothing.
///
/// # Errors
///
/// 400 for a bad name, a wrong passphrase or a damaged file, 404 when the file does not exist.
async fn restore_plan(
    State(state): State<AppState>,
    Json(req): Json<RestoreRequest>,
) -> Result<Json<Plan>, HttpError> {
    let file = backup_file(&backups_dir(&state), &req.file)?;
    let secret = passphrase(req.passphrase)?;
    let root = state.config.data_dir.clone();
    let planned = blocking(move || -> Result<Plan, BackupError> {
        let staged = stage(BufReader::new(File::open(&file)?), &secret, Limits::default())?;
        Ok(plan(&staged, &root))
    })
    .await?
    .map_err(backup_error)?;
    Ok(Json(planned))
}

/// `POST /api/v1/backup/restore`: applies the restore when `confirm` is true; otherwise it is a dry run that returns
/// the plan and writes nothing.
///
/// # Errors
///
/// The errors of the plan route, 409 when a target exists and the restore would replace it without `confirm`.
async fn restore_apply(
    State(state): State<AppState>,
    Json(req): Json<RestoreRequest>,
) -> Result<Json<serde_json::Value>, HttpError> {
    let file = backup_file(&backups_dir(&state), &req.file)?;
    let secret = passphrase(req.passphrase)?;
    let root = state.config.data_dir.clone();
    let confirm = req.confirm;
    let (planned, written, pre_snapshot) =
        blocking(move || -> Result<(Plan, Vec<String>, Option<String>), BackupError> {
            let staged = stage(BufReader::new(File::open(&file)?), &secret, Limits::default())?;
            let planned = plan(&staged, &root);
            // `overwrite` follows `confirm`: a dry run never reaches the write path, and an apply replaces the
            // database file the plan listed (after the pre-restore snapshot `restore` takes first).
            let outcome = restore(&staged, &root, confirm, confirm)?;
            let written = outcome.written.iter().map(|path| path.display().to_string()).collect();
            let pre_snapshot = outcome.pre_snapshot.map(|path| path.display().to_string());
            Ok((planned, written, pre_snapshot))
        })
        .await?
        .map_err(backup_error)?;
    Ok(Json(json!({
        "applied": confirm,
        "written": written,
        "plan": planned,
        "pre_snapshot": pre_snapshot,
        "restart_required": confirm,
    })))
}

/// Turns a passphrase from the request into a secret. The plain `String` is consumed here and not kept.
fn passphrase(text: String) -> Result<SecretString, HttpError> {
    if text.is_empty() {
        return Err(HttpError::new(ErrorCode::BadRequest, "the passphrase is empty"));
    }
    Ok(SecretString::from(text))
}

/// The backups folder under the data directory.
fn backups_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("backups")
}

/// A new backup file name: the prefix, a random UUID and the suffix.
fn new_name() -> String {
    format!("{NAME_PREFIX}{}{NAME_SUFFIX}", uuid::Uuid::new_v4())
}

/// Resolves a client-supplied file name to a path under `dir`. Only names this module generates are accepted, so the
/// name cannot point outside the backups folder.
///
/// # Errors
///
/// 400 for a name this module did not generate, 404 when the file is missing.
fn backup_file(dir: &Path, name: &str) -> Result<PathBuf, HttpError> {
    let id = name.strip_prefix(NAME_PREFIX).and_then(|rest| rest.strip_suffix(NAME_SUFFIX));
    let well_formed =
        id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
    if !well_formed {
        return Err(HttpError::new(ErrorCode::BadRequest, "not a backup file name"));
    }
    let path = dir.join(name);
    if !path.is_file() {
        return Err(HttpError::new(ErrorCode::NotFound, "no such backup"));
    }
    Ok(path)
}

/// Maps a backup error to a status. The messages never carry the passphrase or key material.
fn backup_error(err: BackupError) -> HttpError {
    match err {
        BackupError::Overwrite(_) => HttpError::new(ErrorCode::Conflict, err.to_string()),
        BackupError::Io(_) | BackupError::Encrypt => HttpError::internal(),
        BackupError::Snapshot(_) => HttpError::new(ErrorCode::Internal, err.to_string()),
        other => HttpError::new(ErrorCode::BadRequest, other.to_string()),
    }
}
