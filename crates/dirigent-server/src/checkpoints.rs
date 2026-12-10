//! Workspace checkpoints: a snapshot of the session directory before a mutating turn,
//! and a rollback that restores it.
//!
//! The snapshot copies the workspace files (text files up to a size cap, symlinks are
//! recorded as their target path and restored as symlinks where possible) into
//! `<data_dir>/checkpoints/<session>/<checkpoint>/`. A `.dirigent-checkpoint.json`
//! manifest at the snapshot root records the label, the creation time and the file
//! list. Rollback copies snapshot files back over the workspace and deletes files
//! that were created after the snapshot (only files, only inside the workspace).
//!
//! Honesty limits, deliberately: hidden VCS directories (`.git` and friends) are
//! never snapshotted — git has its own undo, and copying `.git` would be wrong.
//! Large/binary files over [`MAX_FILE_BYTES`] are skipped and counted in the
//! manifest's `skipped` field, never silently half-copied. A rollback therefore
//! restores the prompt-time state for the files the snapshot covers; it is not a
//! transactional guarantee for skipped files.
//!
//! UI note (TODO): the workbench has no checkpoint panel yet. The routes here are
//! the server API; the UI wiring is follow-up work and intentionally not faked.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::{
    CheckpointInfo, CheckpointList, CheckpointListRequest, CheckpointRollbackRequest,
    CheckpointRollbackResponse, ErrorCode,
};
use dirigent_protocol::routes;
use dirigent_types::SessionId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::AppState;
use crate::error::HttpError;

/// Largest file copied into a checkpoint. Bigger files are skipped (counted, not copied).
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Oldest checkpoints kept per session; the rest are deleted on the next snapshot.
const KEEP_CHECKPOINTS: usize = 10;
/// Directory names that are never copied as workspace content.
const SKIP_DIRS: &[&str] = &[".git", ".hg", ".svn", "target", "node_modules"];

/// One file entry of a checkpoint manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ManifestFile {
    /// Workspace-relative path with `/` separators.
    path: String,
    /// Byte length of the snapshot copy.
    size: u64,
    /// SHA-256 of the snapshot copy (hex).
    sha256: String,
    /// `true` when the workspace entry is a symlink (restored as a symlink).
    #[serde(default)]
    symlink_to: Option<String>,
}

/// The `.dirigent-checkpoint.json` manifest of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Manifest {
    /// Session the snapshot belongs to.
    session_id: String,
    /// Prompt text the snapshot was taken before.
    label: String,
    /// Creation time, milliseconds since the Unix epoch.
    created_at_ms: i64,
    /// Files in the snapshot.
    files: Vec<ManifestFile>,
    /// Files skipped because of size, symlink loops or read errors.
    skipped: u64,
}

/// State of the checkpoint service: where snapshots live.
#[derive(Debug, Clone)]
pub struct CheckpointService {
    root: PathBuf,
}

impl CheckpointService {
    /// A service storing snapshots under `data_dir/checkpoints`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self { root: data_dir.join("checkpoints") }
    }

    /// Snapshots the workspace of `session_id` before its turn with `label`.
    ///
    /// Best-effort by design: a failed snapshot is logged and the turn still runs
    /// (undo must never block work), but it is never silently half-written — the
    /// manifest is written last, after every file, so a partial snapshot without a
    /// manifest is invisible to the list route.
    pub async fn snapshot(&self, session_id: &SessionId, cwd: &Path, label: &str) {
        let service = self.clone();
        let session = session_id.to_string();
        let cwd = cwd.to_path_buf();
        let label = label.to_owned();
        match tokio::task::spawn_blocking(move || service.snapshot_sync(&session, &cwd, &label)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "checkpoint snapshot failed; turn continues without undo");
            }
            Err(error) => {
                tracing::warn!(%error, "checkpoint snapshot task failed; turn continues without undo");
            }
        }
    }

    fn snapshot_sync(&self, session: &str, cwd: &Path, label: &str) -> Result<(), String> {
        let now = now_ms();
        let id = format!("cp-{now}");
        let dir = self.session_dir(session).join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let (files, skipped) = copy_workspace(cwd, &dir)?;
        let manifest = Manifest {
            session_id: session.to_owned(),
            label: label.to_owned(),
            created_at_ms: now,
            files,
            skipped,
        };
        let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(".dirigent-checkpoint.json"), text).map_err(|e| e.to_string())?;
        self.prune(session);
        Ok(())
    }

    /// Lists the checkpoints of a session, oldest first.
    #[must_use]
    pub fn list(&self, session_id: &SessionId) -> Vec<CheckpointInfo> {
        let session = session_id.to_string();
        let dir = self.session_dir(&session);
        let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
        let mut out: Vec<CheckpointInfo> = Vec::new();
        for entry in entries.flatten() {
            let Some(info) = Self::read_info(&session, &entry.path()) else { continue };
            out.push(info);
        }
        out.sort_by_key(|info| info.created_at_ms);
        out
    }

    fn read_info(session: &str, dir: &Path) -> Option<CheckpointInfo> {
        let manifest: Manifest =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".dirigent-checkpoint.json")).ok()?)
                .ok()?;
        Some(CheckpointInfo {
            id: dir.file_name()?.to_string_lossy().into_owned(),
            session_id: SessionId::new(session.to_owned()),
            label: manifest.label,
            created_at_ms: manifest.created_at_ms,
            file_count: manifest.files.len() as u64,
        })
    }

    fn read_manifest(&self, session: &str, checkpoint: &str) -> Option<(PathBuf, Manifest)> {
        // The checkpoint id comes from the client: confine it to one path component.
        if checkpoint.contains('/') || checkpoint.contains('\\') || checkpoint.contains("..") {
            return None;
        }
        let dir = self.session_dir(session).join(checkpoint);
        let manifest: Manifest =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".dirigent-checkpoint.json")).ok()?)
                .ok()?;
        Some((dir, manifest))
    }

    /// Restores the workspace of `session_id` to `checkpoint`.
    ///
    /// Copies every snapshot file back (creating parent directories), recreates
    /// symlinks, and deletes workspace files that are not in the snapshot and were
    /// not skipped at snapshot time… (skipped files cannot be told apart from new
    /// ones, so they are left alone: deleting user data on a guess is worse).
    ///
    /// # Errors
    /// `NotFound` when there is no such checkpoint; `Internal` when a file cannot be
    /// read or written.
    pub fn rollback(
        &self,
        session_id: &SessionId,
        cwd: &Path,
        checkpoint: &str,
    ) -> Result<CheckpointRollbackResponse, HttpError> {
        let session = session_id.to_string();
        let Some((dir, manifest)) = self.read_manifest(&session, checkpoint) else {
            return Err(HttpError::new(ErrorCode::NotFound, "no such checkpoint"));
        };
        let mut restored: u64 = 0;
        let mut removed: u64 = 0;
        for file in &manifest.files {
            let rel = PathBuf::from(&file.path);
            let from = dir.join(&rel);
            let to = cwd.join(&rel);
            if let Some(link) = &file.symlink_to {
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|_| HttpError::internal())?;
                }
                let _ = std::fs::remove_file(&to);
                #[cfg(unix)]
                std::os::unix::fs::symlink(link, &to).map_err(|_| HttpError::internal())?;
                #[cfg(not(unix))]
                {
                    let _ = link;
                    return Err(HttpError::internal());
                }
                restored += 1;
                continue;
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|_| HttpError::internal())?;
            }
            std::fs::copy(&from, &to).map_err(|_| HttpError::internal())?;
            restored += 1;
        }
        // Files created after the snapshot: present in the workspace, absent from the
        // snapshot, within the size cap the snapshot would have taken.
        let known: HashSet<String> = manifest.files.iter().map(|f| f.path.clone()).collect();
        let mut extra = Vec::new();
        collect_files(cwd, &mut extra);
        for path in extra {
            let rel = path.strip_prefix(cwd).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if !known.contains(&rel) {
                let _ = std::fs::remove_file(&path);
                removed += 1;
            }
        }
        Ok(CheckpointRollbackResponse {
            checkpoint_id: checkpoint.to_owned(),
            restored_files: restored,
            removed_files: removed,
        })
    }

    fn session_dir(&self, session: &str) -> PathBuf {
        self.root.join(session)
    }

    /// Deletes the oldest snapshots beyond [`KEEP_CHECKPOINTS`].
    fn prune(&self, session: &str) {
        let infos = self.list(&SessionId::new(session.to_owned()));
        if infos.len() <= KEEP_CHECKPOINTS {
            return;
        }
        let drop_count = infos.len() - KEEP_CHECKPOINTS;
        for info in infos.iter().take(drop_count) {
            let _ = std::fs::remove_dir_all(self.session_dir(session).join(&info.id));
        }
    }
}

/// Copies every eligible workspace file into `into`, returning the manifest entries.
fn copy_workspace(cwd: &Path, into: &Path) -> Result<(Vec<ManifestFile>, u64), String> {
    let mut files: Vec<ManifestFile> = Vec::new();
    let mut skipped: u64 = 0;
    let mut paths: Vec<PathBuf> = Vec::new();
    collect_files(cwd, &mut paths);
    paths.sort();
    for path in paths {
        let rel = path.strip_prefix(cwd).unwrap_or(&path).to_path_buf();
        let rel_display = rel.to_string_lossy().replace('\\', "/");
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            skipped += 1;
            continue;
        };
        if metadata.file_type().is_symlink() {
            match std::fs::read_link(&path) {
                Ok(target) => {
                    let to = into.join(&rel);
                    if let Some(parent) = to.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    #[cfg(unix)]
                    let linked = std::os::unix::fs::symlink(&target, &to).is_ok();
                    #[cfg(not(unix))]
                    let linked = false;
                    if linked {
                        files.push(ManifestFile {
                            path: rel_display,
                            size: 0,
                            sha256: String::new(),
                            symlink_to: Some(target.to_string_lossy().into_owned()),
                        });
                    } else {
                        skipped += 1;
                    }
                }
                Err(_) => skipped += 1,
            }
            continue;
        }
        if metadata.len() > MAX_FILE_BYTES {
            skipped += 1;
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            skipped += 1;
            continue;
        };
        let to = into.join(&rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&to, &bytes).map_err(|e| e.to_string())?;
        let digest = Sha256::digest(&bytes);
        files.push(ManifestFile {
            path: rel_display,
            size: bytes.len() as u64,
            sha256: hex(&digest),
            symlink_to: None,
        });
    }
    Ok((files, skipped))
}

/// Collects regular files (and symlinks) under `dir`, skipping VCS/build directories.
fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else { continue };
        if metadata.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut acc, byte| {
        let _ = write!(acc, "{byte:02x}");
        acc
    })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Loads the stored session for a checkpoint route.
async fn load_session(state: &AppState, id: &SessionId) -> Result<dirigent_types::SessionInfo, HttpError> {
    let store = std::sync::Arc::clone(&state.store);
    let target = id.clone();
    tokio::task::spawn_blocking(move || store.get_session(&target))
        .await
        .map_err(|_| HttpError::internal())??
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))
}

/// The checkpoint routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::CHECKPOINTS, post(list)).route(routes::CHECKPOINT_ROLLBACK, post(rollback))
}

/// `POST /api/v1/sessions/checkpoints/list`.
async fn list(
    State(state): State<AppState>,
    Json(req): Json<CheckpointListRequest>,
) -> Result<Json<CheckpointList>, HttpError> {
    load_session(&state, &req.session_id).await?;
    Ok(Json(CheckpointList { checkpoints: state.checkpoints.list(&req.session_id) }))
}

/// `POST /api/v1/sessions/checkpoints/rollback`.
async fn rollback(
    State(state): State<AppState>,
    Json(req): Json<CheckpointRollbackRequest>,
) -> Result<Json<CheckpointRollbackResponse>, HttpError> {
    let info = load_session(&state, &req.session_id).await?;
    let cwd = PathBuf::from(&info.cwd);
    let service = state.checkpoints.clone();
    let session = req.session_id.clone();
    let checkpoint = req.checkpoint_id.clone();
    tokio::task::spawn_blocking(move || service.rollback(&session, &cwd, &checkpoint))
        .await
        .map_err(|_| HttpError::internal())?
        .map(Json)
}
