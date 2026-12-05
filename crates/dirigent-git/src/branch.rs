//! Branch listing, creation, checkout and deletion.

use dirigent_types::git::{BranchInfo, BranchList, CommitInfo};

use crate::error::GitError;
use crate::paths::{check_ref_name, check_rev};
use crate::repo::{Repo, read_spec, write_spec};

/// Fields of `for-each-ref`: full name, object id, upstream, HEAD marker, worktree path; tab-separated.
/// `%x00` is not expanded by `for-each-ref` on git 2.47, so a tab is used: git forbids tabs in ref names.
const REF_FORMAT: &str = "--format=%(refname)\t%(objectname)\t%(upstream:short)\t%(HEAD)\t%(worktreepath)";

/// Fields of `git log` for the delete preview: oid, parents, author name, author e-mail, time, subject.
/// Fields are NUL-separated, records end with a record separator (0x1e).
const LOG_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%s%x1e";

/// Most commits listed by [`Repo::delete_branch_preview`].
const PREVIEW_LIMIT: usize = 50;

/// What [`Repo::checkout`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutOutcome {
    /// HEAD now points at the requested branch, tracking branch or revision.
    Switched,
    /// The branch is checked out in another worktree at this path; git was not run.
    OtherWorktree(String),
}

/// Empty strings from git output mean "absent".
fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

/// `refs/remotes/<remote>/HEAD` entries: exactly one remote component followed by `HEAD`.
fn is_remote_head(name: &str) -> bool {
    matches!(name.split_once('/'), Some((_, "HEAD")))
}

/// First line of git's standard error, for [`GitError::Conflict`] messages.
fn first_line(stderr: &str) -> String {
    stderr.lines().next().unwrap_or_default().to_string()
}

/// True for a 7 to 40 character hexadecimal object id.
fn is_oid(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Lexical checks of [`check_ref_name`], plus rejection of names that start with `refs/`.
fn check_branch_name(name: &str) -> Result<&str, GitError> {
    check_ref_name(name)?;
    if name.starts_with("refs/") {
        return Err(GitError::InvalidInput("branch name starts with refs/".into()));
    }
    Ok(name)
}

impl Repo {
    /// Lists local branches and remote-tracking branches. `refs/remotes/*/HEAD` entries are skipped.
    ///
    /// # Errors
    /// Process errors from `git for-each-ref`.
    pub async fn branches(&self) -> Result<BranchList, GitError> {
        let items = ["for-each-ref", REF_FORMAT, "refs/heads", "refs/remotes"];
        let raw = self.out(&items, read_spec(&self.runner)).await?;
        let mut list = BranchList { current: None, local: Vec::new(), remote: Vec::new() };
        for line in String::from_utf8_lossy(&raw.stdout).lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let [refname, oid, upstream, head, worktree] = fields[..] else {
                continue;
            };
            if let Some(name) = refname.strip_prefix("refs/heads/") {
                let current = head == "*";
                if current {
                    list.current = Some(name.to_string());
                }
                list.local.push(BranchInfo {
                    name: name.to_string(),
                    oid: oid.to_string(),
                    upstream: non_empty(upstream),
                    current,
                    worktree: non_empty(worktree),
                });
            } else if let Some(name) = refname.strip_prefix("refs/remotes/") {
                if is_remote_head(name) {
                    continue;
                }
                list.remote.push(BranchInfo {
                    name: name.to_string(),
                    oid: oid.to_string(),
                    upstream: non_empty(upstream),
                    current: false,
                    worktree: non_empty(worktree),
                });
            }
        }
        Ok(list)
    }

    /// Creates local branch `name` at `start` (default `HEAD`) and switches to it when `checkout` is set.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad name or revision, in which case no ref is created; git's errors otherwise.
    pub async fn create_branch(
        &self,
        name: &str,
        start: Option<&str>,
        checkout: bool,
    ) -> Result<(), GitError> {
        check_branch_name(name)?;
        self.valid_branch_name(name).await?;
        if let Some(rev) = start {
            check_rev(rev)?;
        }
        let mut items = vec!["branch", "--end-of-options", name];
        if let Some(rev) = start {
            items.push(rev);
        }
        self.out(&items, write_spec(&self.runner)).await?;
        if checkout {
            self.switch(&["switch", "--end-of-options", name]).await?;
        }
        Ok(())
    }

    /// Switches HEAD to `name`: a local branch, a remote-tracking branch (creating a tracking branch),
    /// an object id or a tag (detached). A branch checked out in another worktree is not switched.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad revision, [`GitError::Conflict`] when local changes would be
    /// overwritten, git's errors otherwise.
    pub async fn checkout(&self, name: &str) -> Result<CheckoutOutcome, GitError> {
        check_rev(name)?;
        let list = self.branches().await?;
        if let Some(local) = list.local.iter().find(|b| b.name == name) {
            if let (Some(path), false) = (&local.worktree, local.current) {
                return Ok(CheckoutOutcome::OtherWorktree(path.clone()));
            }
            self.switch(&["switch", "--end-of-options", name]).await?;
            return Ok(CheckoutOutcome::Switched);
        }
        if list.remote.iter().any(|b| b.name == name) {
            self.switch(&["switch", "--track", "--end-of-options", name]).await?;
            return Ok(CheckoutOutcome::Switched);
        }
        if is_oid(name) || self.is_tag(name).await? {
            self.switch(&["switch", "--detach", "--end-of-options", name]).await?;
        } else {
            self.switch(&["switch", "--end-of-options", name]).await?;
        }
        Ok(CheckoutOutcome::Switched)
    }

    /// True when `refs/tags/<name>` exists.
    async fn is_tag(&self, name: &str) -> Result<bool, GitError> {
        let full = format!("refs/tags/{name}");
        match self.out(&["rev-parse", "--verify", "-q", full.as_str()], read_spec(&self.runner)).await {
            Ok(_) => Ok(true),
            Err(GitError::Failed { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Runs a switch; "would be overwritten" becomes [`GitError::Conflict`] with git's first line.
    async fn switch(&self, items: &[&str]) -> Result<(), GitError> {
        match self.out(items, write_spec(&self.runner)).await {
            Ok(_) => Ok(()),
            Err(GitError::Failed { stderr, .. }) if stderr.contains("would be overwritten") => {
                Err(GitError::Conflict(first_line(&stderr)))
            }
            Err(e) => Err(e),
        }
    }

    /// Commits reachable from local branch `name` and from no other local branch nor `HEAD`, newest first,
    /// at most 50 of them.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `name` is not a local branch; process errors otherwise.
    pub async fn delete_branch_preview(&self, name: &str) -> Result<Vec<CommitInfo>, GitError> {
        check_branch_name(name)?;
        let list = self.branches().await?;
        if !list.local.iter().any(|b| b.name == name) {
            return Err(GitError::InvalidInput("no such local branch".into()));
        }
        let mut items: Vec<String> = vec![
            "log".into(),
            "-n".into(),
            PREVIEW_LIMIT.to_string(),
            LOG_FORMAT.into(),
            format!("refs/heads/{name}"),
            "--not".into(),
        ];
        for other in list.local.iter().filter(|b| b.name != name) {
            items.push(format!("refs/heads/{}", other.name));
        }
        items.push("HEAD".into());
        let refs: Vec<&str> = items.iter().map(String::as_str).collect();
        let raw = self.out(&refs, read_spec(&self.runner)).await?;
        Ok(String::from_utf8_lossy(&raw.stdout)
            .split('\u{1e}')
            .map(|record| record.trim_matches('\n'))
            .filter(|record| !record.is_empty())
            .filter_map(parse_commit)
            .collect())
    }

    /// Deletes local branch `name`: `git branch -d` (or `-D` when `force`).
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for the current branch, a branch checked out in a worktree, or a bad name;
    /// [`GitError::Conflict`] when `-d` refuses an unmerged branch; git's errors otherwise.
    pub async fn delete_branch(&self, name: &str, force: bool) -> Result<(), GitError> {
        check_branch_name(name)?;
        let list = self.branches().await?;
        let Some(branch) = list.local.iter().find(|b| b.name == name) else {
            return Err(GitError::InvalidInput("no such local branch".into()));
        };
        if branch.current {
            return Err(GitError::InvalidInput("cannot delete the current branch".into()));
        }
        if branch.worktree.is_some() {
            return Err(GitError::InvalidInput("branch is checked out in a worktree".into()));
        }
        let flag = if force { "-D" } else { "-d" };
        match self.out(&["branch", flag, "--end-of-options", name], write_spec(&self.runner)).await {
            Ok(_) => Ok(()),
            Err(GitError::Failed { stderr, .. }) if stderr.contains("not fully merged") => {
                Err(GitError::Conflict(first_line(&stderr)))
            }
            Err(e) => Err(e),
        }
    }
}

/// Parses one record of [`LOG_FORMAT`]; `None` for a malformed record.
fn parse_commit(record: &str) -> Option<CommitInfo> {
    let [oid, parents, name, email, time, subject] = record.split('\0').collect::<Vec<_>>()[..] else {
        return None;
    };
    Some(CommitInfo {
        oid: oid.to_string(),
        parents: parents.split_whitespace().map(str::to_string).collect(),
        author_name: name.to_string(),
        author_email: email.to_string(),
        time_s: time.parse().ok()?,
        subject: subject.to_string(),
        refs: Vec::new(),
    })
}
