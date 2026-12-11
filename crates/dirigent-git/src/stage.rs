// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg — translated to Rust and modified.
//! Staging, unstaging and discarding of whole files and single hunks.
//!
//! Every path passes [`check_rel_path`] first, and every git call puts `--` before the paths.
//! Hunk operations send the patch built by `dirigent_diff` to `git apply` on stdin.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use dirigent_diff::patch::{PatchError, hunk_patch};
use dirigent_types::diff::FileDiff;

use crate::error::GitError;
use crate::paths::check_rel_path;
use crate::repo::{Repo, read_spec, write_spec};
use crate::runner::RunSpec;

/// What `discard` would touch. Nothing is modified to build it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiscardPreview {
    /// Tracked paths with staged or unstaged changes.
    pub files: Vec<String>,
    /// Untracked, non-ignored paths; empty unless the caller asked for them.
    pub untracked: Vec<String>,
}

/// Checks every path; the first failing one decides the error.
fn checked(paths: &[String]) -> Result<Vec<&str>, GitError> {
    paths.iter().map(|p| check_rel_path(p)).collect()
}

/// Splits NUL-separated git output into names; empty fields are dropped.
fn names(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// `head` followed by `--` and `paths`, the shape every path-taking git call here uses.
fn with_paths<'a>(head: &[&'a str], paths: &[&'a str]) -> Vec<&'a str> {
    let mut argv = head.to_vec();
    argv.push("--");
    argv.extend_from_slice(paths);
    argv
}

/// Builds the patch for `hunks` of `file`, after checking the file's paths.
fn patch_for(file: &FileDiff, hunks: &[u32]) -> Result<String, GitError> {
    if hunks.is_empty() {
        return Err(GitError::InvalidInput("no hunks selected".into()));
    }
    check_rel_path(&file.path)?;
    if let Some(old) = &file.old_path {
        check_rel_path(old)?;
    }
    hunk_patch(file, hunks).map_err(|e| {
        let msg = e.to_string();
        match e {
            PatchError::NotText | PatchError::Lossy => GitError::Unsupported(msg),
            PatchError::Malformed { .. } | PatchError::UnknownHunk(_) => GitError::InvalidInput(msg),
        }
    })
}

impl Repo {
    /// Stages `paths` with `git add --`. Paths staged as deletions are skipped (Codeg `git_commit_core`).
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path; otherwise the errors of the git calls.
    pub async fn stage(&self, paths: &[String]) -> Result<(), GitError> {
        let valid = checked(paths)?;
        if valid.is_empty() {
            return Ok(());
        }
        let deleted = names(
            &self
                .query(&with_paths(&["diff", "--cached", "--name-only", "--diff-filter=D", "-z"], &valid))
                .await?,
        );
        let todo: Vec<&str> =
            valid.iter().copied().filter(|p| !deleted.iter().any(|d| d.as_str() == *p)).collect();
        if todo.is_empty() {
            return Ok(());
        }
        self.write(&with_paths(&["add"], &todo)).await
    }

    /// Unstages `paths`: `git restore --staged`, or `git rm --cached` on an unborn branch.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path; otherwise the errors of the git calls.
    pub async fn unstage(&self, paths: &[String]) -> Result<(), GitError> {
        let valid = checked(paths)?;
        if valid.is_empty() {
            return Ok(());
        }
        if self.head().await?.unborn {
            self.write(&with_paths(&["rm", "--cached", "-q"], &valid)).await
        } else {
            self.write(&with_paths(&["restore", "--staged"], &valid)).await
        }
    }

    /// Stages the hunks `hunks` of `file` (`reverse` = unstage them) by applying their patch to the index.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for an unknown hunk or bad path, [`GitError::Unsupported`] for binary files,
    /// otherwise the errors of `git apply`.
    pub async fn stage_hunks(&self, file: &FileDiff, hunks: &[u32], reverse: bool) -> Result<(), GitError> {
        let patch = patch_for(file, hunks)?;
        let mut argv = vec!["apply", "--cached", "--recount", "--whitespace=nowarn"];
        if reverse {
            argv.push("-R");
        }
        argv.push("-");
        self.write_stdin(&argv, patch.into_bytes()).await
    }

    /// Reverts the hunks `hunks` of `file` in the work tree, using the patch on stdin.
    ///
    /// # Errors
    /// Same as [`Repo::stage_hunks`].
    pub async fn discard_hunks(&self, file: &FileDiff, hunks: &[u32]) -> Result<(), GitError> {
        let patch = patch_for(file, hunks)?;
        self.write_stdin(&["apply", "-R", "--recount", "--whitespace=nowarn", "-"], patch.into_bytes()).await
    }

    /// Runs a write command with `input` on stdin, using the repository's write limits.
    async fn write_stdin(&self, argv: &[&str], input: Vec<u8>) -> Result<(), GitError> {
        let spec = RunSpec { stdin: Some(input), ..write_spec(self.runner()) };
        self.out(argv, spec).await.map(|_| ())
    }

    /// Runs a read-only command and returns its stdout.
    async fn query(&self, argv: &[&str]) -> Result<Vec<u8>, GitError> {
        Ok(self.out(argv, read_spec(self.runner())).await?.stdout)
    }

    /// Runs a write command with the repository's write limits and discards its output.
    async fn write(&self, argv: &[&str]) -> Result<(), GitError> {
        self.out(argv, write_spec(self.runner())).await.map(|_| ())
    }

    /// Lists what `discard` would touch, without modifying anything.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path; otherwise the errors of the git calls.
    pub async fn discard_preview(
        &self,
        paths: &[String],
        include_untracked: bool,
    ) -> Result<DiscardPreview, GitError> {
        let valid = checked(paths)?;
        if valid.is_empty() {
            return Ok(DiscardPreview::default());
        }
        let head_args: &[&str] = if self.head().await?.unborn {
            &["diff", "--cached", "--name-only", "-z"]
        } else {
            &["diff", "HEAD", "--name-only", "-z"]
        };
        let files = names(&self.query(&with_paths(head_args, &valid)).await?);
        let untracked = if include_untracked { self.untracked(&valid).await? } else { Vec::new() };
        Ok(DiscardPreview { files, untracked })
    }

    /// Reverts `paths` to HEAD, removes index-only additions and, when asked, deletes untracked files.
    /// A path that is none of these is ignored.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path; otherwise the errors of the git calls.
    pub async fn discard(&self, paths: &[String], include_untracked: bool) -> Result<(), GitError> {
        let valid = checked(paths)?;
        if valid.is_empty() {
            return Ok(());
        }
        let (in_head, index_only) = self.split_by_head(&valid).await?;
        if !in_head.is_empty() {
            let argv =
                with_paths(&["restore", "--source=HEAD", "--staged", "--worktree"], &as_strs(&in_head));
            self.write(&argv).await?;
        }
        if !index_only.is_empty() {
            self.write(&with_paths(&["rm", "-f", "-q"], &as_strs(&index_only))).await?;
        }
        if include_untracked {
            // Re-listed here, never trusted from the caller, so a tracked path cannot be cleaned.
            let stale = self.untracked(&valid).await?;
            if !stale.is_empty() {
                self.write(&with_paths(&["clean", "-f", "-d", "-q"], &as_strs(&stale))).await?;
            }
        }
        Ok(())
    }

    /// Untracked, non-ignored paths under `valid`, listed fresh from git.
    async fn untracked(&self, valid: &[&str]) -> Result<Vec<String>, GitError> {
        let argv = with_paths(&["ls-files", "--others", "--exclude-standard", "-z"], valid);
        Ok(names(&self.query(&argv).await?))
    }

    /// Splits the indexed paths under `valid` into those present in HEAD and those only in the index.
    async fn split_by_head(&self, valid: &[&str]) -> Result<(Vec<String>, Vec<String>), GitError> {
        let in_head = if self.head().await?.unborn {
            Vec::new()
        } else {
            names(&self.query(&with_paths(&["ls-tree", "-r", "--name-only", "-z", "HEAD"], valid)).await?)
        };
        let indexed = names(&self.query(&with_paths(&["ls-files", "--cached", "-z"], valid)).await?);
        let index_only = indexed.into_iter().filter(|p| !in_head.contains(p)).collect();
        Ok((in_head, index_only))
    }
}

/// Borrowed views of owned names, for building argument vectors.
fn as_strs(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

/// Creates the temporary file `ignore_paths` writes before renaming it over `.gitignore`, exclusively
/// (`O_EXCL` via `create_new`): a pre-planted symlink or regular file at a candidate name is never
/// followed or truncated, the next candidate is tried instead. The counter (with the process id) makes
/// each candidate unique to this process.
fn create_ignore_tmp(root: &std::path::Path) -> Result<(PathBuf, std::fs::File), GitError> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let tmp = root.join(format!(
            ".gitignore.dirigent-tmp-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(GitError::Io(e)),
        }
    }
    Err(GitError::InvalidInput("could not create a temporary .gitignore".into()))
}

/// The `.gitignore` line for one repository-relative path: anchored at the root, with glob and comment
/// characters, a leading `!` and a trailing space escaped.
fn ignore_line(path: &str) -> String {
    let mut line = String::with_capacity(path.len() + 8);
    line.push('/');
    let last = path.chars().count().saturating_sub(1);
    for (i, c) in path.chars().enumerate() {
        let escape = matches!(c, '\\' | '*' | '?' | '[' | ']' | '#')
            || (i == 0 && c == '!')
            || (i == last && c == ' ');
        if escape {
            line.push('\\');
        }
        line.push(c);
    }
    line
}

impl Repo {
    /// Appends one ignore line per path to `<root>/.gitignore`, skipping lines already present.
    /// The file is created when absent. Writes go through a temporary file that is renamed into place.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path or when `.gitignore` is a symbolic link;
    /// [`GitError::Io`] for file system failures.
    pub fn ignore_paths(&self, paths: &[String]) -> Result<(), GitError> {
        let valid = checked(paths)?;
        let target = self.root().join(".gitignore");
        let existing = match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(GitError::InvalidInput(".gitignore is a symbolic link".into()));
            }
            Ok(_) => std::fs::read(&target)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(GitError::Io(e)),
        };
        // Compared as bytes so a non-UTF-8 .gitignore keeps its exact content.
        let mut present: std::collections::BTreeSet<Vec<u8>> =
            existing.split(|b| *b == b'\n').map(<[u8]>::to_vec).collect();
        let mut out = existing.clone();
        let mut added = false;
        for path in valid {
            let line = ignore_line(path).into_bytes();
            if !present.insert(line.clone()) {
                continue;
            }
            if !out.is_empty() && !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            out.extend_from_slice(&line);
            out.push(b'\n');
            added = true;
        }
        if !added {
            return Ok(());
        }
        let (tmp, mut file) = create_ignore_tmp(self.root())?;
        let written = file.write_all(&out).and_then(|()| file.flush());
        drop(file);
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(GitError::Io(e));
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(GitError::Io(e));
        }
        Ok(())
    }
}
