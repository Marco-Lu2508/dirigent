//! Stash list, push, apply, pop, drop and clear.
//!
//! Every index is checked against the list before git sees it. Apply and pop report conflicts as an
//! [`OperationResult`] (git keeps the stash entry in that case); other failures are errors.

use dirigent_types::git::{StashEntry, StashList};

use crate::error::GitError;
use crate::operation::OperationResult;
use crate::repo::{Repo, args, read_spec, write_spec};

/// Fields of `git stash list`: object id, reflog selector, reflog subject, commit time.
/// Fields are 0x1f-separated; records end with 0x1e.
const LIST_FORMAT: &str = "--format=%H%x1f%gd%x1f%gs%x1f%ct%x1e";
/// Most entries returned by [`Repo::stash_list`].
const MAX_ENTRIES: usize = 200;
/// Longest stash message, in characters.
const MAX_MESSAGE_CHARS: usize = 500;

fn invalid(msg: &str) -> GitError {
    GitError::InvalidInput(msg.to_string())
}

/// Trimmed UTF-8 text of git output.
fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_string()
}

/// Checks a stash message: at most 500 characters, no control characters (so no newline).
fn check_stash_message(msg: &str) -> Result<(), GitError> {
    if msg.chars().count() > MAX_MESSAGE_CHARS {
        return Err(invalid("stash message too long"));
    }
    if msg.chars().any(char::is_control) {
        return Err(invalid("control character in stash message"));
    }
    Ok(())
}

/// Splits a reflog subject `On <branch>: <msg>` or `WIP on <branch>: <msg>` into (branch, message).
/// A subject with another shape gives an empty branch and the whole subject as the message.
fn split_subject(subject: &str) -> (String, String) {
    let rest = subject.strip_prefix("WIP on ").or_else(|| subject.strip_prefix("On "));
    if let Some((branch, message)) = rest.and_then(|r| r.split_once(": ")) {
        return (branch.to_string(), message.to_string());
    }
    (String::new(), subject.to_string())
}

/// Parses one record of [`LIST_FORMAT`]; `None` for a malformed record.
fn parse_entry(record: &str) -> Option<StashEntry> {
    let [oid, selector, subject, time] = record.split('\u{1f}').collect::<Vec<_>>()[..] else {
        return None;
    };
    let index = selector.strip_prefix("stash@{")?.strip_suffix('}')?.parse().ok()?;
    let (branch, message) = split_subject(subject);
    Some(StashEntry { index, oid: oid.to_string(), message, branch, time_s: time.parse().ok()? })
}

/// Stdout and stderr of a finished git call, trimmed and joined with a newline; empty parts dropped.
fn combined(stdout: &[u8], stderr: &str) -> String {
    let out = lossy(stdout);
    let err = stderr.trim_end();
    [out.as_str(), err].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n")
}

/// Error for a failed stash apply, pop or drop. A refused overwrite becomes a conflict, as with checkout.
fn failure(command: &str, code: Option<i32>, stderr: &str) -> GitError {
    if stderr.contains("would be overwritten") {
        let first = stderr.lines().next().unwrap_or_default().to_string();
        return GitError::Conflict(first);
    }
    GitError::from_stderr(command, code, stderr)
}

impl Repo {
    /// Every stash entry, newest first, without the 200-entry cap.
    async fn stash_all(&self) -> Result<Vec<StashEntry>, GitError> {
        let raw = self.out(&["stash", "list", LIST_FORMAT], read_spec(self.runner())).await?;
        Ok(String::from_utf8_lossy(&raw.stdout)
            .split('\u{1e}')
            .map(|record| record.trim_matches('\n'))
            .filter(|record| !record.is_empty())
            .filter_map(parse_entry)
            .collect())
    }

    /// `stash@{index}` for an entry that exists.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `index` is at or beyond the list length.
    async fn stash_target(&self, index: u32) -> Result<String, GitError> {
        let len = self.stash_all().await?.len();
        if usize::try_from(index).is_ok_and(|i| i < len) {
            Ok(format!("stash@{{{index}}}"))
        } else {
            Err(invalid("no such stash entry"))
        }
    }

    /// The stash list, newest first, at most 200 entries.
    ///
    /// # Errors
    /// Process errors from `git stash list`.
    pub async fn stash_list(&self) -> Result<StashList, GitError> {
        let mut entries = self.stash_all().await?;
        entries.truncate(MAX_ENTRIES);
        Ok(StashList { entries })
    }

    /// Saves the local changes as a new stash entry and returns the list afterwards.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a message that is too long or has control characters;
    /// [`GitError::Conflict`] when there was nothing to save; git's errors otherwise.
    pub async fn stash_push(
        &self,
        message: Option<&str>,
        include_untracked: bool,
        keep_index: bool,
    ) -> Result<StashList, GitError> {
        if let Some(msg) = message {
            check_stash_message(msg)?;
        }
        let mut items = vec!["stash", "push"];
        if include_untracked {
            items.push("--include-untracked");
        }
        if keep_index {
            items.push("--keep-index");
        }
        if let Some(msg) = message {
            items.push("-m");
            items.push(msg);
        }
        // The runner sets GIT_LITERAL_PATHSPECS=1, under which git 2.47 skips untracked files when no
        // pathspec is given; an explicit "." pathspec keeps `--include-untracked` working.
        items.extend(["--", "."]);
        let before = self.stash_all().await?.len();
        self.out(&items, write_spec(self.runner())).await?;
        if self.stash_all().await?.len() == before {
            return Err(GitError::Conflict("no local changes to save".into()));
        }
        self.stash_list().await
    }

    /// Applies stash entry `index` and keeps it in the list.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for an unknown index; process errors otherwise. A conflict is a
    /// result with `completed: false`, not an error.
    pub async fn stash_apply(&self, index: u32) -> Result<OperationResult, GitError> {
        self.stash_run("apply", index).await
    }

    /// Applies stash entry `index` and drops it. With conflicts git keeps the entry; the result then
    /// has `completed: false`.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for an unknown index; process errors otherwise.
    pub async fn stash_pop(&self, index: u32) -> Result<OperationResult, GitError> {
        self.stash_run("pop", index).await
    }

    /// Runs `git stash <verb> stash@{index}` and classifies the outcome.
    async fn stash_run(&self, verb: &str, index: u32) -> Result<OperationResult, GitError> {
        let target = self.stash_target(index).await?;
        let argv = args(&["stash", verb, target.as_str()]);
        let raw = self.runner().run(self.root(), &argv, write_spec(self.runner())).await?;
        match raw.code {
            Some(0) => Ok(OperationResult {
                completed: true,
                conflicts: Vec::new(),
                message: combined(&raw.stdout, &raw.stderr),
            }),
            Some(1) => {
                let conflicts = self.unmerged_paths().await?;
                if conflicts.is_empty() {
                    return Err(failure("stash", raw.code, &raw.stderr));
                }
                Ok(OperationResult {
                    completed: false,
                    conflicts,
                    message: combined(&raw.stdout, &raw.stderr),
                })
            }
            code => Err(failure("stash", code, &raw.stderr)),
        }
    }

    /// Paths with unmerged index entries (`git ls-files -u -z`), sorted and unique.
    async fn unmerged_paths(&self) -> Result<Vec<String>, GitError> {
        let raw = self.out(&["ls-files", "-u", "-z"], read_spec(self.runner())).await?;
        let mut paths: Vec<String> = raw
            .stdout
            .split(|b| *b == 0)
            .filter_map(|record| {
                let tab = record.iter().position(|b| *b == b'\t')?;
                Some(String::from_utf8_lossy(&record[tab + 1..]).into_owned())
            })
            .collect();
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    /// Drops stash entry `index`. Entries behind it move up by one.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for an unknown index; process errors otherwise.
    pub async fn stash_drop(&self, index: u32) -> Result<(), GitError> {
        let target = self.stash_target(index).await?;
        self.out(&["stash", "drop", target.as_str()], write_spec(self.runner())).await.map(|_| ())
    }

    /// Drops every stash entry.
    ///
    /// # Errors
    /// Process errors from `git stash clear`.
    pub async fn stash_clear(&self) -> Result<(), GitError> {
        self.out(&["stash", "clear"], write_spec(self.runner())).await.map(|_| ())
    }
}
