//! Resolves a client's repository reference to a canonical repository: the one place that turns a path from the
//! client into a path the server operates on (part 4, section 7, rules 1 to 4).

use std::path::{Path, PathBuf};

use dirigent_git::GitError;
use dirigent_git::repo::Repo;
use dirigent_protocol::api::{ErrorCode, RepoRef};
use dirigent_types::SessionId;

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::blocking;

/// A resolved repository: the opened repository and its canonical root.
pub(crate) struct Resolved {
    /// The opened repository, its root equal to `root`. Read by the routes of GIT19 onward.
    #[allow(dead_code)]
    pub repo: Repo,
    /// The canonical folder the repository lives in.
    pub root: PathBuf,
}

/// Resolves `reference` to a repository.
///
/// # Errors
/// 404 for an unknown project or session, 403 for a folder outside the allowed roots or a symlink that leaves them,
/// 400 for a folder that is not a repository, a folder that is not a directory, or a worktree that is not listed.
pub(crate) async fn resolve(state: &AppState, reference: &RepoRef) -> Result<Resolved, HttpError> {
    let (folder, worktree) = target_folder(state, reference).await?;
    let folder = canonical_dir(&folder).await?;
    check_allowed(state, reference, &folder).await?;
    let repo = open(state, &folder).await?;
    let Some(worktree) = worktree else {
        return Ok(Resolved { root: folder, repo });
    };
    let wanted = canonical_dir(Path::new(&worktree)).await?;
    let listed = repo.worktrees().await.map_err(HttpError::from)?;
    for entry in listed {
        if let Ok(path) = canonical_dir(Path::new(&entry.path)).await
            && path == wanted
        {
            let repo = open(state, &path).await?;
            return Ok(Resolved { root: path, repo });
        }
    }
    Err(HttpError::new(ErrorCode::BadRequest, "worktree is not a worktree of this repository"))
}

/// The canonical allowed folder of `reference` without opening it as a repository (used by `init`). A worktree
/// reference is refused: a worktree belongs to an existing repository.
///
/// # Errors
/// The errors of [`resolve`] for the folder, 400 when the reference names a worktree.
pub(crate) async fn resolve_folder(state: &AppState, reference: &RepoRef) -> Result<PathBuf, HttpError> {
    let (folder, worktree) = target_folder(state, reference).await?;
    if worktree.is_some() {
        return Err(HttpError::new(ErrorCode::BadRequest, "a worktree cannot be initialised"));
    }
    let folder = canonical_dir(&folder).await?;
    check_allowed(state, reference, &folder).await?;
    Ok(folder)
}

/// The folder a reference points at (not yet canonical) and its worktree, from the store.
async fn target_folder(
    state: &AppState,
    reference: &RepoRef,
) -> Result<(PathBuf, Option<String>), HttpError> {
    match reference {
        RepoRef::Project { project_id, worktree } => {
            let store = state.store.clone();
            let id = project_id.clone();
            let project = blocking(move || store.get_project(&id))
                .await?
                .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "project not found"))?;
            Ok((PathBuf::from(project.path), worktree.clone()))
        }
        RepoRef::Session { session_id, worktree } => {
            let cwd = session_cwd(state, session_id).await?;
            Ok((cwd, worktree.clone()))
        }
    }
}

/// The working directory of a session, from the store.
async fn session_cwd(state: &AppState, id: &SessionId) -> Result<PathBuf, HttpError> {
    let store = state.store.clone();
    let id = id.clone();
    let session = blocking(move || store.get_session(&id))
        .await?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))?;
    Ok(PathBuf::from(session.cwd))
}

/// The canonical form of a folder that must be a directory.
async fn canonical_dir(path: &Path) -> Result<PathBuf, HttpError> {
    let owned = path.to_path_buf();
    let canonical = tokio::task::spawn_blocking(move || std::fs::canonicalize(&owned))
        .await
        .map_err(|_| HttpError::internal())?
        .map_err(|_| HttpError::new(ErrorCode::BadRequest, "folder does not exist"))?;
    if !canonical.is_dir() {
        return Err(HttpError::new(ErrorCode::BadRequest, "not a directory"));
    }
    Ok(canonical)
}

/// The canonical folder must lie inside a configured project root or the server's default folder. A session that
/// belongs to a project must additionally run inside that project's folder (the rule of `sessions.rs`).
async fn check_allowed(state: &AppState, reference: &RepoRef, folder: &Path) -> Result<(), HttpError> {
    if let RepoRef::Session { session_id, .. } = reference {
        let store = state.store.clone();
        let id = session_id.clone();
        let session = blocking(move || store.get_session(&id)).await?;
        if let Some(project_id) = session.and_then(|s| s.project_id) {
            let store = state.store.clone();
            let project = blocking(move || store.get_project(&project_id)).await?;
            let Some(project) = project else {
                return Err(HttpError::new(ErrorCode::NotFound, "project not found"));
            };
            let owner = canonical_dir(Path::new(&project.path)).await?;
            if !folder.starts_with(&owner) {
                return Err(HttpError::new(ErrorCode::Forbidden, "folder is outside the project"));
            }
        }
    }
    let settings = state.settings.get();
    let mut roots: Vec<PathBuf> = settings.general.project_roots.iter().map(PathBuf::from).collect();
    roots.push(state.config.default_cwd.clone());
    for root in roots {
        if let Ok(root) = canonical_dir(&root).await
            && folder.starts_with(&root)
        {
            return Ok(());
        }
    }
    Err(HttpError::new(ErrorCode::Forbidden, "folder is outside the allowed roots"))
}

/// Opens `folder` as a repository whose top level is `folder` itself.
async fn open(state: &AppState, folder: &Path) -> Result<Repo, HttpError> {
    match Repo::open(state.git.runner(), folder).await {
        Ok(repo) => Ok(repo),
        Err(GitError::NotARepo) => Err(HttpError::new(ErrorCode::BadRequest, "not a git repository")),
        Err(err) => Err(err.into()),
    }
}
