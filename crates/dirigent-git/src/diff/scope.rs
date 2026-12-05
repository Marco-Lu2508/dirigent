//! Maps a [`DiffScope`] to the git runs whose output is the diff of that scope.

use dirigent_types::git::DiffScope;

use crate::error::GitError;
use crate::paths::check_rev;
use crate::repo::{Repo, read_spec};

/// The empty tree of git's object format: the old side of a root commit.
pub(super) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// One git run of a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part {
    /// `git diff <pre> <revs>`; no revisions compares the index with the work tree.
    Revs {
        /// Option words placed before the revisions, such as `--cached`.
        pre: &'static [&'static str],
        /// Revisions compared, old side first.
        revs: Vec<String>,
    },
    /// An untracked work-tree file, compared with `/dev/null` through `--no-index`.
    Untracked(String),
}

/// The git runs of `scope`, in the order their files are merged.
pub(super) async fn plan(repo: &Repo, scope: &DiffScope) -> Result<Vec<Part>, GitError> {
    match scope {
        DiffScope::WorkTree => {
            let mut parts = vec![Part::Revs { pre: &[], revs: Vec::new() }];
            parts.extend(untracked(repo).await?.into_iter().map(Part::Untracked));
            Ok(parts)
        }
        DiffScope::Staged => Ok(vec![staged()]),
        DiffScope::Head => {
            if repo.head().await?.unborn {
                return Ok(vec![staged()]);
            }
            Ok(vec![Part::Revs { pre: &[], revs: vec!["HEAD".into()] }])
        }
        DiffScope::Commit { rev } => {
            check_rev(rev)?;
            // The first parent is the old side; a root commit is compared with the empty tree.
            let old =
                parents_of(repo, rev).await?.into_iter().next().unwrap_or_else(|| EMPTY_TREE.to_string());
            Ok(vec![Part::Revs { pre: &[], revs: vec![old, rev.clone()] }])
        }
        DiffScope::Range { from, to } => {
            check_rev(from)?;
            check_rev(to)?;
            Ok(vec![Part::Revs { pre: &[], revs: vec![from.clone(), to.clone()] }])
        }
        DiffScope::Stash { index } => {
            let reference = format!("stash@{{{index}}}");
            let mut parts =
                vec![Part::Revs { pre: &[], revs: vec![format!("{reference}^1"), reference.clone()] }];
            // The untracked files of a stash live in its third parent; they are all new.
            let untracked_ref = format!("{reference}^3");
            if has_object(repo, &untracked_ref).await? {
                parts.push(Part::Revs { pre: &[], revs: vec![EMPTY_TREE.to_string(), untracked_ref] });
            }
            Ok(parts)
        }
    }
}

/// The index against `HEAD`, or against the empty tree on an unborn branch.
fn staged() -> Part {
    Part::Revs { pre: &["--cached"], revs: Vec::new() }
}

/// Paths of untracked, non-ignored files, sorted by git.
async fn untracked(repo: &Repo) -> Result<Vec<String>, GitError> {
    let raw =
        repo.out(&["ls-files", "--others", "--exclude-standard", "-z"], read_spec(&repo.runner)).await?;
    Ok(raw
        .stdout
        .split(|b| *b == 0)
        .filter(|t| !t.is_empty())
        .map(|t| String::from_utf8_lossy(t).into_owned())
        .collect())
}

/// Parent object ids of `rev` (empty for a root commit).
async fn parents_of(repo: &Repo, rev: &str) -> Result<Vec<String>, GitError> {
    let raw = repo.out(&["rev-list", "--parents", "-n1", rev, "--"], read_spec(&repo.runner)).await?;
    Ok(String::from_utf8_lossy(&raw.stdout).split_whitespace().skip(1).map(str::to_string).collect())
}

/// True when `reference` resolves to an object. A missing reference is `false`; other failures are errors.
async fn has_object(repo: &Repo, reference: &str) -> Result<bool, GitError> {
    match repo.out(&["rev-parse", "--verify", "-q", reference], read_spec(&repo.runner)).await {
        Ok(_) => Ok(true),
        Err(GitError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}
