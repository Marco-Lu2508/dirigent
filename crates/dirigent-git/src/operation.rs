//! Merge, rebase, continue and abort: the operations that can stop on conflicts.
//!
//! Revisions pass [`check_rev`] and reach git after `--end-of-options`, so they are never read as flags.
//! Exit status 1 with unmerged paths means the operation stopped on conflicts; that is a result, not a failure.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use dirigent_types::git::{GitAuthor, OperationKind};

use crate::error::GitError;
use crate::paths::check_rev;
use crate::repo::{Repo, args, read_spec, write_spec};
use crate::runner::{GitRunner, RawOutput, RunSpec};

/// Parameters of a merge into the current branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeSpec {
    /// Revision to merge in.
    pub rev: String,
    /// Create a merge commit even when fast-forward is possible.
    pub no_ff: bool,
    /// Squash the merged commits into one change without a merge commit.
    pub squash: bool,
}

/// Outcome of an operation that may stop on conflicts instead of finishing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationResult {
    /// True when the operation finished; false when it stopped and needs a resolution.
    pub completed: bool,
    /// Paths that still have conflicts.
    pub conflicts: Vec<String>,
    /// Message git printed, for display.
    pub message: String,
}

/// Call parameters for operations that may run hooks and take a while.
fn long_spec(runner: &GitRunner) -> RunSpec {
    RunSpec {
        timeout: runner.config().long_timeout,
        stdin: None,
        max_stdout: runner.config().max_output,
        read_only: false,
        env: Vec::new(),
    }
}

/// Trimmed UTF-8 text of git output.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_string()
}

/// First line of git's standard error, for [`GitError::Conflict`] messages.
fn first_line(stderr: &str) -> String {
    stderr.lines().next().unwrap_or_default().to_string()
}

/// A failed command as [`GitError::Failed`]. Git writes hook output to standard output, so both streams are kept.
fn failed(command: &str, raw: &RawOutput) -> GitError {
    let out = text(&raw.stdout);
    let stderr = match (raw.stderr.trim().is_empty(), out.is_empty()) {
        (_, true) => raw.stderr.clone(),
        (true, false) => out,
        (false, false) => format!("{}\n{out}", raw.stderr.trim_end()),
    };
    GitError::Failed { command: command.to_string(), code: raw.code, stderr }
}

/// The operation whose marker file or directory exists in the git directory `dir`.
///
/// A squash merge never writes `MERGE_HEAD`: git stages the merged changes and leaves `SQUASH_MSG`
/// (plus `MERGE_MSG`, and `AUTO_MERGE` while conflicts are open) behind, waiting for the commit — with
/// or without conflicts. It is the same guided flow as a merge (resolve, then continue with a commit),
/// so it is reported as [`OperationKind::Merge`]; without this marker a squash conflict was invisible
/// (`operation_state() == None`, no banner, no continue).
fn state_in(dir: &Path) -> Option<OperationKind> {
    if dir.join("MERGE_HEAD").exists() || dir.join("SQUASH_MSG").exists() {
        Some(OperationKind::Merge)
    } else if dir.join("rebase-merge").is_dir() || dir.join("rebase-apply").is_dir() {
        Some(OperationKind::Rebase)
    } else {
        None
    }
}

impl Repo {
    /// The operation in progress, read from the git directory: `Merge` when `MERGE_HEAD` exists or a
    /// squash merge waits staged (`SQUASH_MSG`, with or without conflicts — a squash writes no
    /// `MERGE_HEAD`), `Rebase` when `rebase-merge/` or `rebase-apply/` exists, otherwise `None`.
    ///
    /// # Errors
    /// Process errors from `git rev-parse --absolute-git-dir`.
    pub async fn operation_state(&self) -> Result<Option<OperationKind>, GitError> {
        let raw = self.run_raw(&["rev-parse", "--absolute-git-dir"], read_spec(&self.runner)).await?;
        if raw.code != Some(0) {
            return Err(GitError::from_stderr("rev-parse", raw.code, &raw.stderr));
        }
        let dir = PathBuf::from(text(&raw.stdout));
        Ok(state_in(&dir))
    }

    /// Merges `spec.rev` into the current branch. Git's editor is off, so the merge commit gets git's default message.
    ///
    /// A merge that conflicts gives `completed: false` with the unmerged paths. `author` is the identity used
    /// when the repository has none.
    ///
    /// # Errors
    /// [`GitError::Conflict`] while an operation is in progress, [`GitError::InvalidInput`] for a bad revision or
    /// when no identity is available, [`GitError::Failed`] for any other failure (hook output included).
    pub async fn merge(
        &self,
        spec: &MergeSpec,
        author: Option<&GitAuthor>,
    ) -> Result<OperationResult, GitError> {
        self.refuse_if_in_progress().await?;
        check_rev(&spec.rev)?;
        let identity = self.identity_flags(author).await?;
        let mut items = vec!["merge", "--no-edit"];
        if spec.no_ff {
            items.push("--no-ff");
        }
        if spec.squash {
            items.push("--squash");
        }
        items.push("--end-of-options");
        items.push(&spec.rev);
        let raw = self.run_identified(identity, &items, long_spec(&self.runner)).await?;
        self.outcome("merge", raw).await
    }

    /// Rebases the current branch onto `onto`. A dirty work tree is refused with git's first line as
    /// [`GitError::Conflict`]; a rebase that stops on a conflict gives `completed: false`. `author` is the identity
    /// used when the repository has none.
    ///
    /// # Errors
    /// [`GitError::Conflict`] while an operation is in progress or the work tree is dirty,
    /// [`GitError::InvalidInput`] for a bad revision or when no identity is available, [`GitError::Failed`] otherwise.
    pub async fn rebase(&self, onto: &str, author: Option<&GitAuthor>) -> Result<OperationResult, GitError> {
        self.refuse_if_in_progress().await?;
        check_rev(onto)?;
        let identity = self.identity_flags(author).await?;
        let raw = self
            .run_identified(identity, &["rebase", "--end-of-options", onto], long_spec(&self.runner))
            .await?;
        if raw.code != Some(0) && raw.stderr.contains("cannot rebase") {
            return Err(GitError::Conflict(first_line(&raw.stderr)));
        }
        self.outcome("rebase", raw).await
    }

    /// Continues operation `op`: `git commit --no-edit` for a merge, `git rebase --continue` for a rebase.
    /// Refused with [`GitError::Conflict`] and no change while unmerged paths remain. `author` is the identity
    /// used when the repository has none.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `op` is not in progress or no identity is available;
    /// [`GitError::Conflict`] with unmerged paths; [`GitError::Failed`] otherwise.
    pub async fn continue_op(
        &self,
        op: OperationKind,
        author: Option<&GitAuthor>,
    ) -> Result<OperationResult, GitError> {
        self.require_state(op).await?;
        let pending = self.unmerged().await?;
        if !pending.is_empty() {
            return Err(GitError::Conflict(format!("{} unresolved path(s)", pending.len())));
        }
        let identity = self.identity_flags(author).await?;
        let (items, command): (&[&str], &str) = match op {
            OperationKind::Merge => (&["commit", "--no-edit"], "commit"),
            OperationKind::Rebase => (&["rebase", "--continue"], "rebase"),
        };
        let raw = self.run_identified(identity, items, long_spec(&self.runner)).await?;
        self.outcome(command, raw).await
    }

    /// Aborts operation `op`: `git merge --abort` or `git rebase --abort`. A squash merge has no
    /// `MERGE_HEAD`, so `merge --abort` refuses ("no merge to abort"); its abort is a hard reset to
    /// `HEAD`, which also clears `SQUASH_MSG`/`AUTO_MERGE` and the staged squash changes.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `op` is not in progress; process errors otherwise.
    pub async fn abort(&self, op: OperationKind) -> Result<(), GitError> {
        self.require_state(op).await?;
        if op == OperationKind::Merge && self.is_squash_only().await {
            self.out(&["reset", "-q", "--hard", "HEAD"], write_spec(&self.runner)).await?;
            return Ok(());
        }
        let items: &[&str] = match op {
            OperationKind::Merge => &["merge", "--abort"],
            OperationKind::Rebase => &["rebase", "--abort"],
        };
        self.out(items, write_spec(&self.runner)).await?;
        Ok(())
    }

    /// Runs `git <items>` in the repository and returns the raw result, whatever the exit code.
    async fn run_raw(&self, items: &[&str], spec: RunSpec) -> Result<RawOutput, GitError> {
        self.runner.run(self.root(), &args(items), spec).await
    }

    /// Runs `git <identity> <items>` (the identity flags come first, as `-c` options) and returns the raw result.
    async fn run_identified(
        &self,
        identity: Vec<OsString>,
        items: &[&str],
        spec: RunSpec,
    ) -> Result<RawOutput, GitError> {
        let mut argv = identity;
        argv.extend(args(items));
        self.runner.run(self.root(), &argv, spec).await
    }

    /// True when a squash merge is staged: `SQUASH_MSG` present but no `MERGE_HEAD`.
    async fn is_squash_only(&self) -> bool {
        let raw = self.run_raw(&["rev-parse", "--absolute-git-dir"], read_spec(&self.runner)).await;
        let Ok(raw) = raw else { return false };
        if raw.code != Some(0) {
            return false;
        }
        let dir = PathBuf::from(text(&raw.stdout));
        dir.join("SQUASH_MSG").exists() && !dir.join("MERGE_HEAD").exists()
    }

    /// Refuses with [`GitError::Conflict`] when any operation is in progress.
    async fn refuse_if_in_progress(&self) -> Result<(), GitError> {
        match self.operation_state().await? {
            Some(_) => Err(GitError::Conflict("an operation is already in progress".into())),
            None => Ok(()),
        }
    }

    /// Requires `op` to be the operation in progress; otherwise [`GitError::InvalidInput`].
    async fn require_state(&self, op: OperationKind) -> Result<(), GitError> {
        match self.operation_state().await? {
            Some(current) if current == op => Ok(()),
            _ => Err(GitError::InvalidInput("no such operation in progress".into())),
        }
    }

    /// Unmerged paths of the index, sorted bytewise.
    async fn unmerged(&self) -> Result<Vec<String>, GitError> {
        let raw =
            self.out(&["diff", "--name-only", "--diff-filter=U", "-z"], read_spec(&self.runner)).await?;
        let mut names: Vec<String> = raw
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        names.sort();
        Ok(names)
    }

    /// Turns a finished command into a result: exit 0 completes; exit 1 with unmerged paths stops;
    /// anything else is [`GitError::Failed`] with `command` named.
    async fn outcome(&self, command: &str, raw: RawOutput) -> Result<OperationResult, GitError> {
        if raw.code == Some(0) {
            return Ok(OperationResult {
                completed: true,
                conflicts: Vec::new(),
                message: text(&raw.stdout),
            });
        }
        if raw.code == Some(1) {
            let conflicts = self.unmerged().await?;
            if !conflicts.is_empty() {
                return Ok(OperationResult { completed: false, conflicts, message: text(&raw.stdout) });
            }
        }
        Err(failed(command, &raw))
    }
}
