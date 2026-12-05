//! Linked worktrees: listing, adding, dirty-file check and removal.

use std::path::{Path, PathBuf};

use dirigent_types::git::WorktreeInfo;

use crate::error::GitError;
use crate::paths::check_rev;
use crate::repo::{Repo, args, read_spec, write_spec};

/// Shorthand for an [`GitError::InvalidInput`] with a static message.
fn invalid(msg: &str) -> GitError {
    GitError::InvalidInput(msg.to_string())
}

/// First line of git's standard error, for [`GitError::Conflict`] messages.
fn first_line(stderr: &str) -> String {
    stderr.lines().next().unwrap_or_default().to_string()
}

/// Longest slug kept by [`default_worktree_dir`], in characters.
const MAX_SLUG: usize = 60;

/// What [`Repo::worktree_add`] creates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeAddSpec {
    /// Branch checked out in the new worktree.
    pub branch: String,
    /// Create `branch` first (`git worktree add -b`) instead of checking out an existing one.
    pub new_branch: bool,
    /// Revision the new branch starts from; only allowed with `new_branch`. `None` means `HEAD`.
    pub start: Option<String>,
    /// Absolute path of the new worktree. It must not exist, and its parent must.
    pub path: PathBuf,
}

/// Characters kept in a worktree directory name.
fn keep_slug_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// Directory for a worktree of `project` named after `slug`: `<data_dir>/worktrees/<project>/<slug>`.
///
/// The slug keeps `[A-Za-z0-9._-]`, maps every other character to `-`, collapses repeated `-`,
/// strips leading `.` and `-`, and is cut to 60 characters. An empty result becomes `wt`.
#[must_use]
pub fn default_worktree_dir(data_dir: &Path, project: &str, slug: &str) -> PathBuf {
    let mut clean = String::new();
    for c in slug.chars() {
        let mapped = if keep_slug_char(c) { c } else { '-' };
        if mapped == '-' && clean.ends_with('-') {
            continue;
        }
        clean.push(mapped);
    }
    let trimmed = clean.trim_start_matches(['.', '-']);
    let cut: String = trimmed.chars().take(MAX_SLUG).collect();
    let name = if cut.is_empty() { "wt".to_string() } else { cut };
    data_dir.join("worktrees").join(project).join(name)
}

/// An entry with every flag clear.
fn blank(main: bool) -> WorktreeInfo {
    WorktreeInfo {
        path: String::new(),
        branch: None,
        oid: None,
        detached: false,
        main,
        locked: false,
        prunable: false,
        project_id: None,
    }
}

/// Parses `git worktree list --porcelain -z`: NUL-separated fields, an empty field ends a record.
/// The first record is the main worktree.
fn parse_worktrees(bytes: &[u8]) -> Vec<WorktreeInfo> {
    let mut entries = Vec::new();
    let mut cur: Option<WorktreeInfo> = None;
    for field in bytes.split(|b| *b == 0) {
        if field.is_empty() {
            if let Some(entry) = cur.take() {
                entries.push(entry);
            }
            continue;
        }
        let entry = cur.get_or_insert_with(|| blank(entries.is_empty()));
        let text = String::from_utf8_lossy(field);
        if let Some(path) = text.strip_prefix("worktree ") {
            entry.path = path.to_string();
        } else if let Some(oid) = text.strip_prefix("HEAD ") {
            // An unborn HEAD is printed as all zeros.
            entry.oid = (!oid.bytes().all(|b| b == b'0')).then(|| oid.to_string());
        } else if let Some(name) = text.strip_prefix("branch refs/heads/") {
            entry.branch = Some(name.to_string());
        } else if text == "detached" {
            entry.detached = true;
        } else if text == "locked" || text.starts_with("locked ") {
            entry.locked = true;
        } else if text == "prunable" || text.starts_with("prunable ") {
            entry.prunable = true;
        }
    }
    if let Some(entry) = cur.take() {
        entries.push(entry);
    }
    entries
}

/// Paths named by `git status --porcelain=v2 -z`: changed, renamed (new name), unmerged and untracked
/// entries. Ignored entries are not requested, so `!` records are skipped.
fn parse_dirty(bytes: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut fields = bytes.split(|b| *b == 0).map(|f| String::from_utf8_lossy(f).into_owned());
    while let Some(field) = fields.next() {
        // Space-separated parts per record kind; the path is the remainder after the last fixed part.
        let (count, has_orig) = match field.chars().next() {
            Some('1') => (9, false),
            Some('2') => (10, true),
            Some('u') => (11, false),
            Some('?') => (2, false),
            _ => continue,
        };
        if has_orig {
            // A rename record is followed by its original path as a separate field.
            let _ = fields.next();
        }
        if let Some(path) = field.splitn(count, ' ').last() {
            names.push(path.to_string());
        }
    }
    names
}

/// True when the path git printed (`entry`) names the same directory as `target`, which is canonical.
fn same_path(entry: &str, target: &Path) -> bool {
    Path::new(entry) == target || std::fs::canonicalize(entry).is_ok_and(|c| c == target)
}

impl Repo {
    /// Lists the worktrees of the repository, main first. `project_id` is always `None` here; the server fills it.
    ///
    /// # Errors
    /// Process errors from `git worktree list`.
    pub async fn worktrees(&self) -> Result<Vec<WorktreeInfo>, GitError> {
        let items = ["worktree", "list", "--porcelain", "-z"];
        let raw = self.out(&items, read_spec(&self.runner)).await?;
        Ok(parse_worktrees(&raw.stdout))
    }

    /// The entry of a linked (not main) worktree at `path`.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `path` is not a worktree of this repository, or is the main one.
    async fn linked_entry(&self, path: &Path) -> Result<WorktreeInfo, GitError> {
        let target = std::fs::canonicalize(path).map_err(|_| invalid("path is not a worktree"))?;
        let found = self.worktrees().await?.into_iter().find(|w| same_path(&w.path, &target));
        match found {
            None => Err(invalid("path is not a worktree of this repository")),
            Some(w) if w.main => Err(invalid("the main worktree cannot be used here")),
            Some(w) => Ok(w),
        }
    }

    /// Adds a linked worktree as described by `spec` and returns its entry.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad branch name or revision, a relative path, an existing target,
    /// a missing parent directory or `start` without `new_branch`; [`GitError::Conflict`] when the branch
    /// exists (with `new_branch`) or is checked out elsewhere; git's errors otherwise.
    pub async fn worktree_add(&self, spec: &WorktreeAddSpec) -> Result<WorktreeInfo, GitError> {
        self.valid_branch_name(&spec.branch).await?;
        if !spec.path.is_absolute() {
            return Err(invalid("worktree path is not absolute"));
        }
        if std::fs::symlink_metadata(&spec.path).is_ok() {
            return Err(invalid("worktree path already exists"));
        }
        if !spec.path.parent().is_some_and(Path::is_dir) {
            return Err(invalid("worktree parent directory is missing"));
        }
        if spec.start.is_some() && !spec.new_branch {
            return Err(invalid("start needs new_branch"));
        }
        if let Some(rev) = &spec.start {
            check_rev(rev)?;
        }
        let path_text = spec.path.to_str().ok_or_else(|| invalid("worktree path is not UTF-8"))?;
        let list = self.branches().await?;
        if spec.new_branch && list.local.iter().any(|b| b.name == spec.branch) {
            return Err(GitError::Conflict("branch already exists".into()));
        }
        if list.local.iter().any(|b| b.name == spec.branch && b.worktree.is_some()) {
            return Err(GitError::Conflict("branch is checked out in another worktree".into()));
        }
        let mut items: Vec<&str> = vec!["worktree", "add"];
        if spec.new_branch {
            items.extend(["-b", spec.branch.as_str()]);
        }
        items.extend(["--", path_text]);
        if let (true, Some(rev)) = (spec.new_branch, spec.start.as_deref()) {
            items.push(rev);
        }
        self.out(&items, write_spec(&self.runner)).await?;
        let canonical = std::fs::canonicalize(&spec.path)?;
        self.worktrees().await?.into_iter().find(|w| same_path(&w.path, &canonical)).ok_or_else(|| {
            GitError::Failed {
                command: "worktree".into(),
                code: None,
                stderr: "new worktree is not listed".into(),
            }
        })
    }

    /// Paths of the changed and untracked files of the linked worktree at `path`.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `path` is not a linked worktree of this repository; process errors otherwise.
    pub async fn worktree_dirty_files(&self, path: &Path) -> Result<Vec<String>, GitError> {
        let entry = self.linked_entry(path).await?;
        let cwd = PathBuf::from(&entry.path);
        let argv = args(&["status", "--porcelain=v2", "-z", "-uall"]);
        let raw = self.runner.run(&cwd, &argv, read_spec(&self.runner)).await?;
        if raw.code != Some(0) {
            return Err(GitError::from_stderr("status", raw.code, &raw.stderr));
        }
        Ok(parse_dirty(&raw.stdout))
    }

    /// Removes the linked worktree at `path`. Git refuses a dirty or locked tree unless `force` is set.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for the main or an unrelated path; [`GitError::Conflict`] when git refuses
    /// because of local changes or a lock; git's errors otherwise.
    pub async fn worktree_remove(&self, path: &Path, force: bool) -> Result<(), GitError> {
        let entry = self.linked_entry(path).await?;
        let target = entry.path;
        let mut items: Vec<&str> = vec!["worktree", "remove"];
        if force {
            items.push("--force");
        }
        items.extend(["--", target.as_str()]);
        let argv = args(&items);
        let raw = self.runner.run(self.root(), &argv, write_spec(&self.runner)).await?;
        if raw.code == Some(0) {
            return Ok(());
        }
        if raw.stderr.contains("--force") || raw.stderr.contains("locked") {
            return Err(GitError::Conflict(first_line(&raw.stderr)));
        }
        Err(GitError::from_stderr("worktree", raw.code, &raw.stderr))
    }
}
