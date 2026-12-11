//! `FILES_LIST`: the entries of one directory under a project root.

use std::io::Read as _;
use std::path::Path;

use axum::Json;
use axum::extract::State;
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot, kind_of, list_dir};
use dirigent_protocol::api::{FilesListRequest, FilesListResponse};
use dirigent_protocol::routes;
use dirigent_types::{DirEntry, FileKind};

use super::{blocking, client_path, refuse};
use crate::app::AppState;
use crate::error::HttpError;

/// The route name used in logs of refused requests.
const ROUTE: &str = routes::FILES_LIST;

/// Bytes read from a regular file to classify it in a root listing.
const SNIFF_LEN: usize = 8 * 1024;
/// Files above this size are download only; their head is not read for classification.
const TOO_LARGE_BYTES: u64 = 10 * 1024 * 1024;

/// `POST /api/v1/files/list`: sorted entries of the directory `path` of project `root`.
///
/// An empty `path` lists the project root itself (the protocol documents it and the file browser mounts with
/// it). `WorkspacePath` cannot represent the root, so that one case lists `root.path()` directly here.
///
/// No ignore index is wired into the server yet, so every entry is reported with `ignored` set to `false`.
///
/// # Errors
///
/// 400 for an invalid identifier or path, 404 for an unknown root or missing directory, and the other mappings of
/// [`super::roots::http_error`].
pub async fn handle(
    State(state): State<AppState>,
    Json(req): Json<FilesListRequest>,
) -> Result<Json<FilesListResponse>, HttpError> {
    let root = super::roots::resolve_root(&state, &req.root)?;
    // Entries the index skipped (ignore rules, hidden names) are marked. Without an index nothing is marked.
    // The index is created lazily if the registration hook did not run; creating it starts no build.
    let index = state.search.indexes.get_or_create(&req.root, &root);
    let (root_id, raw) = (req.root.clone(), req.path.clone());
    if req.path.is_empty() {
        let entries = blocking(move || list_root(&root, &|p: &WorkspacePath| index.ignored(p)))
            .await?
            .map_err(|e| refuse(ROUTE, &root_id, &raw, &FilesError::Io(e.kind())))?;
        return Ok(Json(FilesListResponse { entries }));
    }
    let dir = client_path(ROUTE, &req.root, &req.path)?;
    let entries = blocking(move || list_dir(&root, &dir, &|p: &WorkspacePath| index.ignored(p)))
        .await?
        .map_err(|e| refuse(ROUTE, &root_id, &raw, &e))?;
    Ok(Json(FilesListResponse { entries }))
}

/// The entries of the project root itself, sorted like a [`list_dir`] listing (directories first, then by
/// case-insensitive name). Symlinks are not followed out of the root: a link whose target lies outside the
/// root (or is dangling) is a binary file of size 0, mirroring `dirigent-files`.
fn list_root(
    root: &WorkspaceRoot,
    ignored: &dyn Fn(&WorkspacePath) -> bool,
) -> Result<Vec<DirEntry>, std::io::Error> {
    let mut entries = Vec::new();
    for item in std::fs::read_dir(root.path())? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else { continue };
        let Ok(path) = WorkspacePath::new(&name) else { continue };
        let meta = std::fs::symlink_metadata(item.path())?;
        let is_ignored = ignored(&path);
        let entry = if meta.file_type().is_symlink() {
            describe_root_symlink(root, name, path, is_ignored)
        } else if meta.is_dir() {
            DirEntry { name, path, is_dir: true, size: 0, kind: FileKind::Text, ignored: is_ignored }
        } else if meta.is_file() {
            let size = meta.len();
            let kind = sniff_kind(&item.path(), size, &name);
            DirEntry { name, path, is_dir: false, size, kind, ignored: is_ignored }
        } else {
            DirEntry { name, path, is_dir: false, size: 0, kind: FileKind::Binary, ignored: is_ignored }
        };
        entries.push(entry);
    }
    entries.sort_by(|a, b| {
        (!a.is_dir)
            .cmp(&!b.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// The entry of a symlinked child of the root: described from its target only when the target resolves
/// inside the root, otherwise a binary placeholder (its content is never read).
fn describe_root_symlink(
    root: &WorkspaceRoot,
    name: String,
    path: WorkspacePath,
    is_ignored: bool,
) -> DirEntry {
    let outside = || DirEntry {
        name: name.clone(),
        path: path.clone(),
        is_dir: false,
        size: 0,
        kind: FileKind::Binary,
        ignored: is_ignored,
    };
    let Ok(target) = root.resolve(&path) else { return outside() };
    let Ok(meta) = std::fs::metadata(&target) else { return outside() };
    if meta.is_dir() {
        return DirEntry { name, path, is_dir: true, size: 0, kind: FileKind::Text, ignored: is_ignored };
    }
    let size = if meta.is_file() { meta.len() } else { 0 };
    let kind = if meta.is_file() { sniff_kind(&target, size, &name) } else { FileKind::Binary };
    DirEntry { name, path, is_dir: false, size, kind, ignored: is_ignored }
}

/// The kind of a regular file, from its extension and head bytes via [`kind_of`]. Files above the open
/// limit are not read (`kind_of` answers `TooLarge` from the size alone).
fn sniff_kind(file: &Path, size: u64, name: &str) -> FileKind {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("");
    let head = if size > TOO_LARGE_BYTES {
        Vec::new()
    } else {
        std::fs::File::open(file)
            .and_then(|handle| {
                let mut head = Vec::with_capacity(SNIFF_LEN);
                handle.take(SNIFF_LEN as u64).read_to_end(&mut head)?;
                Ok(head)
            })
            .unwrap_or_default()
    };
    kind_of(file, &head, size, ext)
}
