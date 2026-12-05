//! Change watcher: reports repository changes after a debounce window.
//!
//! The watcher watches the git directory and the common directory without recursion, and
//! `<common>/refs` recursively. Work-tree files are not watched, so editing source files never
//! produces a callback; only git's own state files do.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use crate::error::GitError;

/// Quiet period after which a burst of file events becomes one callback.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// Which parts of a repository changed within one debounce window.
// The four flags are the public contract of the change watcher; a state enum would be less direct.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GitChange {
    /// `HEAD` was written: the checked-out branch or the detached commit moved.
    pub head: bool,
    /// The index (the staging area) was written.
    pub index: bool,
    /// A branch, a tag or `packed-refs` changed.
    pub refs: bool,
    /// An operation started or ended: `MERGE_HEAD`, `CHERRY_PICK_HEAD` or a rebase directory.
    pub operation: bool,
}

impl GitChange {
    /// True when at least one flag is set.
    fn any(self) -> bool {
        self.head || self.index || self.refs || self.operation
    }

    /// The union of two changes.
    fn union(self, other: GitChange) -> GitChange {
        GitChange {
            head: self.head || other.head,
            index: self.index || other.index,
            refs: self.refs || other.refs,
            operation: self.operation || other.operation,
        }
    }

    /// Classifies one changed path. Paths under `refs_dir` count as references.
    /// Lock files are never a change: git creates and renames them, and the rename is reported
    /// on the real name.
    fn of_path(path: &Path, refs_dir: &Path) -> GitChange {
        let mut change = GitChange::default();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return change;
        };
        if path.extension().is_some_and(|ext| ext == "lock") {
            return change;
        }
        match name {
            "HEAD" => change.head = true,
            "index" => change.index = true,
            "packed-refs" => change.refs = true,
            "MERGE_HEAD" | "CHERRY_PICK_HEAD" | "rebase-merge" | "rebase-apply" => change.operation = true,
            _ => {}
        }
        if path.starts_with(refs_dir) {
            change.refs = true;
        }
        change
    }
}

/// Whether a notify event kind can change a repository. Reads and metadata-only changes are
/// ignored; a file closed after writing counts as a content change.
fn is_change(kind: EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => false,
        _ => true,
    }
}

/// Watches one repository and calls back after each debounce window that changed it.
///
/// Dropping the watcher drops the debouncer, which stops the watches of notify.
pub struct GitWatcher {
    /// Keeps the notify watches alive; dropped with the watcher.
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

impl GitWatcher {
    /// Starts watching the repository at `root` and calls `on_change` once per debounce window in
    /// which something changed. The callback never receives an all-false change.
    ///
    /// # Errors
    /// [`GitError::NotARepo`] when `root` is not a repository (or does not exist),
    /// [`GitError::NotInstalled`] when git cannot be started, [`GitError::Io`] when a directory
    /// cannot be watched.
    pub fn start(
        root: &Path,
        on_change: impl Fn(GitChange) + Send + 'static,
    ) -> Result<GitWatcher, GitError> {
        let root = std::fs::canonicalize(root).map_err(|_| GitError::NotARepo)?;
        let git_dir = absolute_from(&root, rev_parse(&root, "--absolute-git-dir")?);
        let common_dir = absolute_from(&root, rev_parse(&root, "--git-common-dir")?);
        let refs_dir = common_dir.join("refs");

        let handler = move |result: DebounceEventResult| match result {
            Ok(events) => {
                let mut change = GitChange::default();
                for event in &events {
                    if !is_change(event.event.kind) {
                        continue;
                    }
                    for path in &event.event.paths {
                        change = change.union(GitChange::of_path(path, &refs_dir));
                    }
                }
                if change.any() {
                    on_change(change);
                }
            }
            Err(errors) => tracing::warn!(?errors, "git watcher reported errors"),
        };
        let mut debouncer = new_debouncer(DEBOUNCE, None, handler).map_err(to_io)?;
        debouncer.watch(&git_dir, RecursiveMode::NonRecursive).map_err(to_io)?;
        if common_dir != git_dir {
            debouncer.watch(&common_dir, RecursiveMode::NonRecursive).map_err(to_io)?;
        }
        debouncer.watch(common_dir.join("refs"), RecursiveMode::Recursive).map_err(to_io)?;
        Ok(GitWatcher { _debouncer: debouncer })
    }
}

/// Converts a notify error into the I/O variant of [`GitError`].
fn to_io(err: notify::Error) -> GitError {
    GitError::Io(std::io::Error::other(err))
}

/// Joins a path git printed relative to `root` onto `root`; absolute paths are kept.
fn absolute_from(root: &Path, printed: PathBuf) -> PathBuf {
    if printed.is_absolute() { printed } else { root.join(printed) }
}

/// Runs `git rev-parse <flag>` in `root` with no user or system configuration and returns the
/// first line of its output as a path.
fn rev_parse(root: &Path, flag: &str) -> Result<PathBuf, GitError> {
    let output = Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .args(["rev-parse", flag])
        .output()
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => GitError::NotInstalled,
            _ => GitError::Io(err),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(GitError::from_stderr(&format!("rev-parse {flag}"), output.status.code(), &stderr));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(PathBuf::from(stdout.lines().next().unwrap_or_default()))
}
