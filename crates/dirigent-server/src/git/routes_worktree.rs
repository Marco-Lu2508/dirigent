//! Linked worktrees: list, add, open as a project and remove.
//!
//! The roots rule mirrors `projects::paths::resolve_folder`: a folder must lie in a configured project root, and any
//! folder is allowed when no root is configured. A worktree under `<data_dir>/worktrees` is the one exception, because
//! the server created it.

use std::path::{Component, Path, PathBuf};

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_git::repo::Repo;
use dirigent_git::worktree::{WorktreeAddSpec, default_worktree_dir};
use dirigent_protocol::api::{
    ErrorCode, GitRepoRequest, GitWorktreeAddRequest, GitWorktreeRef, GitWorktreeRemoveRequest,
    GitWorktreeRemoveResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_store::projects::NewProject;
use dirigent_types::{GlobalEvent, ProjectInfo, WorktreeInfo, WorktreeList};

use super::error::audit;
use super::guard::require_trusted;
use super::resolve::resolve;
use crate::app::AppState;
use crate::error::HttpError;
use crate::projects::{check_name, load, publish_upserted, store_error};
use crate::sessions::now_ms;

/// A request the client got wrong, with a fixed message.
fn bad(message: &str) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// Folders a worktree may be created in or opened from: the configured roots and `<data_dir>/worktrees`.
struct Roots {
    /// Canonical configured project roots that exist.
    configured: Vec<PathBuf>,
    /// Canonical `<data_dir>/worktrees`, the folder the server creates worktrees in.
    worktrees: PathBuf,
}

impl Roots {
    fn load(state: &AppState) -> Self {
        let settings = state.settings.get();
        let configured = settings
            .general
            .project_roots
            .iter()
            .filter_map(|root| std::fs::canonicalize(root).ok())
            .collect();
        let data_dir =
            std::fs::canonicalize(&state.config.data_dir).unwrap_or_else(|_| state.config.data_dir.clone());
        Self { configured, worktrees: data_dir.join("worktrees") }
    }

    /// Whether the canonical folder `path` lies in one of the allowed places.
    fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.worktrees) || self.configured.iter().any(|root| path.starts_with(root))
    }
}

/// Rule for a new worktree path: absolute, no `..`, and its nearest existing ancestor (canonical) inside the roots.
/// The missing part of the path cannot hold a symlink, so the ancestor decides where the new folder lands.
fn may_create_at(path: &Path, roots: &Roots) -> bool {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Some(parent) = path.parent() else { return false };
    // `symlink_metadata` so a dangling symlink counts as existing and is then refused by `canonicalize`.
    let Some(anchor) = parent.ancestors().find(|a| std::fs::symlink_metadata(a).is_ok()) else {
        return false;
    };
    let Ok(canon) = std::fs::canonicalize(anchor) else { return false };
    // The part of `parent` below the anchor does not exist yet, so it holds no symlink: it is appended as written.
    let tail = parent.strip_prefix(anchor).unwrap_or(Path::new(""));
    roots.holds(&canon.join(tail))
}

/// The folder segment of `<data_dir>/worktrees/<segment>` a repository's default worktrees go under.
fn project_segment(repo: &RepoRef) -> String {
    match repo {
        RepoRef::Project { project_id, .. } => project_id.as_str().to_owned(),
        RepoRef::Session { .. } => "session".to_owned(),
    }
}

/// Every registered project with its canonical path, canonicalised once per call.
fn project_index(state: &AppState) -> Result<Vec<(PathBuf, ProjectInfo)>, HttpError> {
    let projects = state.store.list_projects().map_err(store_error)?;
    Ok(projects
        .into_iter()
        .filter_map(|project| std::fs::canonicalize(&project.path).ok().map(|canon| (canon, project)))
        .collect())
}

/// The project registered at the canonical folder `path`, if any.
fn project_at(index: &[(PathBuf, ProjectInfo)], path: &Path) -> Option<ProjectInfo> {
    index.iter().find(|(canon, _)| canon.as_path() == path).map(|(_, project)| project.clone())
}

/// Checks that `target` is a linked worktree of `repo`: listed by git and not the main tree.
async fn require_linked(repo: &Repo, target: &Path) -> Result<(), HttpError> {
    for entry in repo.worktrees().await? {
        if std::fs::canonicalize(&entry.path).is_ok_and(|canon| canon.as_path() == target) {
            return if entry.main { Err(bad("the main worktree cannot be used here")) } else { Ok(()) };
        }
    }
    Err(bad("path is not a worktree of this repository"))
}

/// `POST git/worktrees`: the worktrees of the repository, each with the project registered at its path.
async fn list(
    State(state): State<AppState>,
    Json(req): Json<GitRepoRequest>,
) -> Result<Json<WorktreeList>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let mut worktrees = resolved.repo.worktrees().await?;
    let index = project_index(&state)?;
    for entry in &mut worktrees {
        let canon = std::fs::canonicalize(&entry.path).ok();
        entry.project_id = canon.and_then(|path| project_at(&index, &path)).map(|project| project.id);
    }
    Ok(Json(WorktreeList { worktrees }))
}

/// `POST git/worktree/add`: creates a linked worktree on a branch. Without `path` it goes under the data dir.
async fn add(
    State(state): State<AppState>,
    Json(req): Json<GitWorktreeAddRequest>,
) -> Result<Json<WorktreeInfo>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    // `git worktree add` checks files out: on a prepared repository that runs smudge filters and the
    // post-checkout hook, so it goes through the same trust gate as every other write.
    require_trusted(&state, &resolved.repo).await?;
    let path = match &req.path {
        Some(raw) => {
            let path = PathBuf::from(raw);
            if !may_create_at(&path, &Roots::load(&state)) {
                return Err(bad("worktree path is outside the project roots"));
            }
            path
        }
        // `default_worktree_dir` applies the same cleaning as the UI's `slug`, so the raw branch name is passed.
        None => default_worktree_dir(&state.config.data_dir, &project_segment(&req.repo), &req.branch),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| bad("worktree parent directory cannot be created"))?;
    }
    let spec = WorktreeAddSpec {
        branch: req.branch.clone(),
        new_branch: req.new_branch,
        start: req.start.clone(),
        path,
    };
    let mut info = resolved.repo.worktree_add(&spec).await?;
    let index = project_index(&state)?;
    info.project_id = project_at(&index, Path::new(&info.path)).map(|project| project.id);
    audit("git.worktree.add", &resolved.root, &format!("new_branch={}", req.new_branch));
    state.git.touch(&resolved.root);
    Ok(Json(info))
}

/// `POST git/worktree/open`: registers a linked worktree as a project, or returns the project already there.
async fn open(
    State(state): State<AppState>,
    Json(req): Json<GitWorktreeRef>,
) -> Result<Json<ProjectInfo>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let target = std::fs::canonicalize(&req.path).map_err(|_| bad("worktree does not exist"))?;
    require_linked(&resolved.repo, &target).await?;
    let index = project_index(&state)?;
    if let Some(existing) = project_at(&index, &target) {
        return Ok(Json(load(&state, &existing.id)?));
    }
    if !Roots::load(&state).holds(&target) {
        return Err(bad("worktree is outside the configured project roots"));
    }
    let name = target.file_name().map_or_else(|| "project".to_owned(), |n| n.to_string_lossy().into_owned());
    check_name(&name)?;
    let path = target.to_str().ok_or_else(|| bad("worktree path is not valid UTF-8"))?.to_owned();
    let new = NewProject { path, name, color: None, default_agent: None, sort_order: 0 };
    let added = state.store.add_project(&new, now_ms()).map_err(store_error)?;
    let project = load(&state, &added.id)?;
    publish_upserted(&state, project.clone());
    audit("git.worktree.open", &resolved.root, "registered=true");
    Ok(Json(project))
}

/// `POST git/worktree/remove`: previews without `confirm`; with it removes the worktree and its project, if any.
async fn remove(
    State(state): State<AppState>,
    Json(req): Json<GitWorktreeRemoveRequest>,
) -> Result<Json<GitWorktreeRemoveResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    let target = std::fs::canonicalize(&req.path).map_err(|_| bad("worktree does not exist"))?;
    require_linked(&resolved.repo, &target).await?;
    let dirty_files = resolved.repo.worktree_dirty_files(&target).await?;
    if !req.confirm {
        return Ok(Json(GitWorktreeRemoveResponse { performed: false, dirty_files, removed_project: None }));
    }
    require_trusted(&state, &resolved.repo).await?;
    if !req.force && !dirty_files.is_empty() {
        return Err(HttpError::new(
            ErrorCode::Conflict,
            "the worktree has changes; remove with force to discard them",
        ));
    }
    // The project is looked up before the folder goes: its canonical path needs the folder to exist.
    let index = project_index(&state)?;
    let project_id = project_at(&index, &target).map(|project| project.id);
    resolved.repo.worktree_remove(&target, req.force).await?;
    if let Some(id) = &project_id {
        state.scripts.stop_project(id);
        state.store.clear_project_links(id).map_err(store_error)?;
        state.store.remove_project(id).map_err(store_error)?;
        state.hub.publish_global(GlobalEvent::ProjectRemoved { id: id.clone() });
    }
    audit(
        "git.worktree.remove",
        &resolved.root,
        &format!("force={} project={}", req.force, project_id.is_some()),
    );
    state.git.touch(&resolved.root);
    Ok(Json(GitWorktreeRemoveResponse { performed: true, dirty_files, removed_project: project_id }))
}

/// The worktree routes.
pub(super) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::GIT_WORKTREES, post(list))
        .route(routes::GIT_WORKTREE_ADD, post(add))
        .route(routes::GIT_WORKTREE_OPEN, post(open))
        .route(routes::GIT_WORKTREE_REMOVE, post(remove))
}
