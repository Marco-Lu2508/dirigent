//! Paths of task worktrees and the only code that deletes them (design section 7).
//!
//! Rules: every task worktree lives at `<home>/tasks/<task_id>/<run_id>`; ids are checked as path components before
//! they are joined; a delete target is resolved first (`resolve_removal`) and must lie strictly inside the canonical
//! task root; removal looks at every entry with `symlink_metadata` and never follows a symlink: a link is unlinked,
//! what it points to is left alone.

use std::fs;
use std::path::{Component, Path, PathBuf};

use dirigent_git::worktree::default_worktree_dir;
use dirigent_types::{TaskId, TaskRunId};

use crate::error::OrchError;

/// Longest id accepted as a path component, in bytes.
pub const MAX_COMPONENT: usize = 128;
/// Longest task title, in characters.
pub const MAX_TITLE_CHARS: usize = 200;
/// Deepest directory tree the remover walks; a deeper tree is refused instead of followed.
const MAX_DEPTH: usize = 128;

/// Why a path was refused or a removal failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// A value is not allowed in a path or branch name.
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// The target does not lie inside the task root.
    #[error("path is outside the task root")]
    Outside,
    /// A filesystem call failed.
    #[error("io error: {0}")]
    Io(String),
}

impl From<PathError> for OrchError {
    fn from(error: PathError) -> Self {
        match error {
            PathError::Invalid(_) | PathError::Outside => Self::NotAllowed,
            PathError::Io(text) => Self::Git(format!("task files: {text}")),
        }
    }
}

fn io(error: &std::io::Error) -> PathError {
    PathError::Io(error.kind().to_string())
}

/// What [`remove_task_dir`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// Nothing was there.
    Absent,
    /// The target was a symlink; only the link was removed.
    LinkRemoved,
    /// A directory tree was removed.
    TreeRemoved,
}

/// How a delete target resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// Nothing exists at the target.
    Absent,
    /// The target is a symlink; the path is the link entry itself, inside the root.
    Link(PathBuf),
    /// The target is a real file or directory; the path is canonical and inside the root.
    Tree(PathBuf),
}

/// The directory that holds every task worktree: `<home>/tasks`.
#[must_use]
pub fn task_root(home: &Path) -> PathBuf {
    home.join("tasks")
}

/// `true` when `path` lies strictly inside `root` (component-wise, so `/a/tasks2` is not inside `/a/tasks`) and has no
/// `..` component. Both arguments must be canonical when used for a delete decision.
#[must_use]
pub fn contained_in(path: &Path, root: &Path) -> bool {
    path != root
        && path.starts_with(root)
        && path.components().all(|part| !matches!(part, Component::ParentDir | Component::CurDir))
}

/// Checks that an id is safe as one path component and as part of a branch name: 1 to 128 bytes of `[A-Za-z0-9_-]`.
///
/// # Errors
///
/// [`PathError::Invalid`] for anything else (empty, `.`, `..`, `/`, NUL, unicode, too long).
pub fn check_component<'a>(text: &'a str, what: &'static str) -> Result<&'a str, PathError> {
    let ok = !text.is_empty()
        && text.len() <= MAX_COMPONENT
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(text) } else { Err(PathError::Invalid(what)) }
}

/// `<home>/tasks/<task_id>/<run_id>`. `home` must be absolute.
///
/// # Errors
///
/// [`PathError::Invalid`] for a relative home or an id that is not a safe component.
pub fn task_worktree_path(home: &Path, task: &TaskId, run: &TaskRunId) -> Result<PathBuf, PathError> {
    if !home.is_absolute() {
        return Err(PathError::Invalid("home directory"));
    }
    let task = check_component(task.as_str(), "task id")?;
    let run = check_component(run.as_str(), "run id")?;
    Ok(task_root(home).join(task).join(run))
}

/// `dirigent/task/<task_id>-<run_id>`: built from checked ids only; it reaches git as one argv element.
///
/// # Errors
///
/// [`PathError::Invalid`] for an id that is not a safe component.
pub fn task_branch(task: &TaskId, run: &TaskRunId) -> Result<String, PathError> {
    let task = check_component(task.as_str(), "task id")?;
    let run = check_component(run.as_str(), "run id")?;
    Ok(format!("dirigent/task/{task}-{run}"))
}

/// The slug of a title after the GIT12 table (`[A-Za-z0-9._-]` kept, the rest `-`, runs of `-` collapsed, leading
/// `.` and `-` stripped, 60 characters at most, `wt` when nothing is left). `../../etc` gives `etc`.
#[must_use]
pub fn task_slug(title: &str) -> String {
    let dir = default_worktree_dir(Path::new("/"), "p", title);
    dir.file_name().map_or_else(|| "wt".to_owned(), |name| name.to_string_lossy().into_owned())
}

/// Checks a task title: not blank, at most 200 characters, no control characters (NUL included).
///
/// # Errors
///
/// [`PathError::Invalid`] when a rule is broken.
pub fn check_title(title: &str) -> Result<(), PathError> {
    if title.trim().is_empty()
        || title.chars().count() > MAX_TITLE_CHARS
        || title.chars().any(char::is_control)
    {
        return Err(PathError::Invalid("task title"));
    }
    Ok(())
}

/// Creates `<home>/tasks` (refusing a symlink there) and returns the canonical home.
///
/// # Errors
///
/// [`PathError`] when `home` is relative, the root is a symlink or a directory cannot be created.
pub fn prepare_task_root(home: &Path) -> Result<PathBuf, PathError> {
    if !home.is_absolute() {
        return Err(PathError::Invalid("home directory"));
    }
    fs::create_dir_all(home).map_err(|e| io(&e))?;
    let canonical = fs::canonicalize(home).map_err(|e| io(&e))?;
    let root = task_root(&canonical);
    if fs::symlink_metadata(&root).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(PathError::Invalid("task root is a symlink"));
    }
    fs::create_dir_all(&root).map_err(|e| io(&e))?;
    Ok(canonical)
}

/// Creates `<home>/tasks/<task_id>` (one level, refusing a symlink or a file there) and returns the canonical home and
/// the canonical task directory, which is checked to lie inside the task root.
///
/// # Errors
///
/// [`PathError`] for a bad id or home, a symlink in the way, or a failed filesystem call.
pub fn ensure_task_dir(home: &Path, task: &TaskId) -> Result<(PathBuf, PathBuf), PathError> {
    let home = prepare_task_root(home)?;
    let root = fs::canonicalize(task_root(&home)).map_err(|e| io(&e))?;
    let dir = root.join(check_component(task.as_str(), "task id")?);
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(PathError::Invalid("task directory")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&dir).map_err(|e| io(&e))?,
        Err(e) => return Err(io(&e)),
    }
    let canonical = fs::canonicalize(&dir).map_err(|e| io(&e))?;
    if !contained_in(&canonical, &root) {
        return Err(PathError::Outside);
    }
    Ok((home, canonical))
}

/// Decides what a removal of `target` would touch, without touching it.
///
/// A symlink target resolves to the link entry (its parent is canonicalised, the link is not followed); anything else
/// is canonicalised. Either result must be strictly inside the canonical `root`.
///
/// # Errors
///
/// [`PathError::Outside`] when the result is not inside the root; [`PathError::Io`] for other failures.
pub fn resolve_removal(root: &Path, target: &Path) -> Result<Resolved, PathError> {
    let root = match fs::canonicalize(root) {
        Ok(root) => root,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Resolved::Absent),
        Err(e) => return Err(io(&e)),
    };
    let meta = match fs::symlink_metadata(target) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Resolved::Absent),
        Err(e) => return Err(io(&e)),
    };
    if meta.file_type().is_symlink() {
        let name = target.file_name().ok_or(PathError::Invalid("removal target"))?;
        let parent = target.parent().ok_or(PathError::Invalid("removal target"))?;
        let entry = fs::canonicalize(parent).map_err(|e| io(&e))?.join(name);
        return if contained_in(&entry, &root) { Ok(Resolved::Link(entry)) } else { Err(PathError::Outside) };
    }
    let canonical = fs::canonicalize(target).map_err(|e| io(&e))?;
    if contained_in(&canonical, &root) { Ok(Resolved::Tree(canonical)) } else { Err(PathError::Outside) }
}

/// Removes `target` (a task directory or one worktree) after [`resolve_removal`] accepted it. Symlinks are never
/// followed: a link is unlinked and what it points to stays.
///
/// # Errors
///
/// As [`resolve_removal`], plus [`PathError::Io`] when an entry cannot be removed.
pub fn remove_task_dir(root: &Path, target: &Path) -> Result<Removal, PathError> {
    match resolve_removal(root, target)? {
        Resolved::Absent => Ok(Removal::Absent),
        Resolved::Link(entry) => {
            fs::remove_file(&entry).or_else(|_| fs::remove_dir(&entry)).map_err(|e| io(&e))?;
            Ok(Removal::LinkRemoved)
        }
        Resolved::Tree(path) => {
            remove_entry(&path, 0)?;
            Ok(Removal::TreeRemoved)
        }
    }
}

/// Removes one entry; a directory is emptied first. `symlink_metadata` keeps a link from being seen as its target.
fn remove_entry(path: &Path, depth: usize) -> Result<(), PathError> {
    if depth > MAX_DEPTH {
        return Err(PathError::Io("directory tree is too deep".to_owned()));
    }
    let meta = fs::symlink_metadata(path).map_err(|e| io(&e))?;
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(|e| io(&e))? {
            remove_entry(&entry.map_err(|e| io(&e))?.path(), depth + 1)?;
        }
        fs::remove_dir(path).map_err(|e| io(&e))
    } else {
        fs::remove_file(path).map_err(|e| io(&e))
    }
}
