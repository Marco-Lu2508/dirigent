//! Commits, log and reset.
//!
//! A commit stages its paths first and remembers which of them were new to the index, so a refused
//! commit undoes exactly what this call staged. Every path and revision is checked before git sees it.

use std::ffi::OsString;

use dirigent_types::git::{CommitInfo, GitAuthor, LogPage};

use crate::error::GitError;
use crate::paths::{check_rel_path, check_rev};
use crate::repo::{Repo, args, read_spec, write_spec};
use crate::runner::{RawOutput, subcommand};

/// Longest commit message, in characters.
const MAX_MESSAGE_CHARS: usize = 20_000;
/// Stderr kept in the error of a refused commit.
const MAX_ERROR_STDERR: usize = 2048;
/// Commits listed by a reset preview.
const PREVIEW_COMMITS: usize = 50;
/// Log record format: fields end with 0x1f, records end with 0x1e.
const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%ct%x1f%s%x1f%D%x1e";

/// What to commit and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSpec {
    /// The message: 1 to 20,000 characters, no NUL. Comment lines are stripped by git.
    pub message: String,
    /// Paths to stage before committing. Empty means: commit what is already staged.
    pub paths: Vec<String>,
    /// Replace the tip commit instead of adding one.
    pub amend: bool,
    /// Allow a commit with no changes.
    pub allow_empty: bool,
    /// Append a `Signed-off-by:` trailer.
    pub signoff: bool,
    /// Identity used only when git has no identity configured.
    pub author: Option<GitAuthor>,
}

/// Outcome of a successful commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitResult {
    /// Full object id of the new `HEAD`.
    pub oid: String,
    /// Number of files the commit touches (root-aware diff of the new `HEAD`).
    pub committed_files: u32,
}

/// Parameters of one page of the commit log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogQuery {
    /// Revision to start from. `None` means `HEAD`; an unborn `HEAD` then gives an empty page.
    pub rev: Option<String>,
    /// Only commits that touch this path.
    pub path: Option<String>,
    /// Only commits whose author name or e-mail contains this text (case-insensitive, fixed string).
    pub author: Option<String>,
    /// Commits to skip before the page.
    pub offset: u32,
    /// Commits to return at most.
    pub limit: u32,
}

/// What a reset would discard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetPreview {
    /// Tracked files with uncommitted changes that a hard reset would overwrite. Empty for soft and mixed.
    pub lost_files: Vec<String>,
    /// Commits reachable from `HEAD` but not from the target, newest first, at most 50.
    pub lost_commits: Vec<CommitInfo>,
}

/// How far a reset goes: `HEAD` only, `HEAD` and the index, or also the work tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    /// Move `HEAD` only.
    Soft,
    /// Move `HEAD` and reset the index.
    Mixed,
    /// Move `HEAD`, the index and the work tree.
    Hard,
}

impl Repo {
    /// Commits the staged changes, after staging `req.paths` when given.
    ///
    /// A refused commit unstages the paths this call staged for the first time and returns
    /// [`GitError::Failed`] with the start of git's error output (hook output included).
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad message, path or identity; [`GitError::Failed`] for a refused commit.
    pub async fn commit(&self, req: &CommitSpec) -> Result<CommitResult, GitError> {
        check_message(&req.message)?;
        for path in &req.paths {
            check_rel_path(path)?;
        }
        let identity = self.identity_flags(req.author.as_ref()).await?;
        let first_time = if req.paths.is_empty() { Vec::new() } else { self.stage_paths(&req.paths).await? };

        let mut argv = identity;
        argv.extend(args(&["commit", "-F", "-", "--cleanup=strip"]));
        if req.amend {
            argv.push(OsString::from("--amend"));
        }
        if req.allow_empty {
            argv.push(OsString::from("--allow-empty"));
        }
        if req.signoff {
            argv.push(OsString::from("--signoff"));
        }
        let raw = self.git_raw(argv, Some(req.message.clone().into_bytes()), true).await?;
        if raw.code != Some(0) {
            if let Err(e) = self.unstage_own(&first_time).await {
                tracing::warn!(target: "git", "could not unstage after a refused commit: {e}");
            }
            return Err(GitError::Failed {
                command: "commit".into(),
                code: raw.code,
                stderr: head_bytes(&raw.stderr, MAX_ERROR_STDERR),
            });
        }

        let oid = text(&self.run_ok(args(&["rev-parse", "HEAD"]), None, false).await?.stdout);
        let files = self
            .run_ok(
                args(&["diff-tree", "--no-commit-id", "--name-only", "-r", "-z", "--root", "HEAD"]),
                None,
                false,
            )
            .await?;
        let committed_files = u32::try_from(nul_names(&files.stdout).len()).unwrap_or(u32::MAX);
        Ok(CommitResult { oid, committed_files })
    }

    /// `-c user.name=..` and `-c user.email=..` when git has no identity and `author` is given; empty otherwise.
    pub(crate) async fn identity_flags(&self, author: Option<&GitAuthor>) -> Result<Vec<OsString>, GitError> {
        let var = self.git_raw(args(&["var", "GIT_AUTHOR_IDENT"]), None, false).await?;
        if var.code == Some(0) {
            return Ok(Vec::new());
        }
        let Some(author) = author else {
            return Err(GitError::InvalidInput("Set your name and e-mail in Settings > Git".into()));
        };
        check_identity_part(&author.name)?;
        check_identity_part(&author.email)?;
        Ok(vec![
            OsString::from("-c"),
            OsString::from(format!("user.name={}", author.name)),
            OsString::from("-c"),
            OsString::from(format!("user.email={}", author.email)),
        ])
    }

    /// Stages `paths`, skipping staged deletions. Returns the paths that had no index entry before this call
    /// and have one after it.
    async fn stage_paths(&self, paths: &[String]) -> Result<Vec<String>, GitError> {
        let before = self.index_names(paths).await?;
        let deleted = nul_names(
            &self
                .run_ok(args(&["diff", "--cached", "--name-only", "--diff-filter=D", "-z"]), None, false)
                .await?
                .stdout,
        );
        let to_stage: Vec<&String> = paths.iter().filter(|p| !deleted.contains(p)).collect();
        if !to_stage.is_empty() {
            let mut argv = args(&["add", "-A", "--"]);
            argv.extend(to_stage.iter().map(|p| OsString::from(p.as_str())));
            self.run_ok(argv, None, true).await?;
        }
        let after = self.index_names(paths).await?;
        Ok(after.into_iter().filter(|n| !before.contains(n)).collect())
    }

    /// Names among `paths` that have an index entry, from `git ls-files -s -z`.
    async fn index_names(&self, paths: &[String]) -> Result<Vec<String>, GitError> {
        let mut argv = args(&["ls-files", "-s", "-z", "--"]);
        argv.extend(paths.iter().map(|p| OsString::from(p.as_str())));
        let raw = self.run_ok(argv, None, false).await?;
        let mut names: Vec<String> = Vec::new();
        for record in raw.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let line = String::from_utf8_lossy(record);
            if let Some((_, name)) = line.split_once('\t').filter(|(_, n)| !names.iter().any(|x| x == n)) {
                names.push(name.to_string());
            }
        }
        Ok(names)
    }

    /// Removes `names` from the index again. On an unborn branch `restore` cannot run, so `rm --cached` does it.
    async fn unstage_own(&self, names: &[String]) -> Result<(), GitError> {
        if names.is_empty() {
            return Ok(());
        }
        let head = self.head().await?;
        let mut argv = if head.unborn {
            args(&["rm", "-q", "--cached", "--"])
        } else {
            args(&["restore", "--staged", "--"])
        };
        argv.extend(names.iter().map(|n| OsString::from(n.as_str())));
        self.run_ok(argv, None, true).await?;
        Ok(())
    }

    /// Runs git with the runner's limits and returns the raw result, whatever the exit code.
    async fn git_raw(
        &self,
        argv: Vec<OsString>,
        stdin: Option<Vec<u8>>,
        write: bool,
    ) -> Result<RawOutput, GitError> {
        let runner = self.runner();
        let mut spec = if write { write_spec(runner) } else { read_spec(runner) };
        spec.stdin = stdin;
        runner.run(self.root(), &argv, spec).await
    }

    /// Like [`Self::git_raw`], but a non-zero exit becomes an error classified by [`GitError::from_stderr`].
    async fn run_ok(
        &self,
        argv: Vec<OsString>,
        stdin: Option<Vec<u8>>,
        write: bool,
    ) -> Result<RawOutput, GitError> {
        let name = subcommand(&argv);
        let raw = self.git_raw(argv, stdin, write).await?;
        if raw.code == Some(0) {
            return Ok(raw);
        }
        Err(GitError::from_stderr(&name, raw.code, &raw.stderr))
    }
}

/// Checks a commit message: 1 to 20,000 characters, no NUL.
fn check_message(message: &str) -> Result<(), GitError> {
    let chars = message.chars().count();
    if chars == 0 || chars > MAX_MESSAGE_CHARS {
        return Err(GitError::InvalidInput("commit message must be 1 to 20000 characters".into()));
    }
    if message.contains('\0') {
        return Err(GitError::InvalidInput("commit message contains NUL".into()));
    }
    Ok(())
}

/// Checks one part of an author identity: non-blank, no control characters, no `<` or `>`.
fn check_identity_part(value: &str) -> Result<(), GitError> {
    if value.trim().is_empty() || value.chars().any(|c| c.is_control() || c == '<' || c == '>') {
        return Err(GitError::InvalidInput(
            "author name or e-mail is empty or has forbidden characters".into(),
        ));
    }
    Ok(())
}

/// The first `max` bytes of `s`, cut back to a character boundary.
fn head_bytes(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Trimmed UTF-8 text of git output.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_string()
}

/// The non-empty NUL-separated names of `git ... -z` output.
fn nul_names(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

impl Repo {
    /// One page of the commit log, newest first. An unborn `HEAD` with no `rev` gives an empty page.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad revision or path; process errors otherwise.
    pub async fn log(&self, q: &LogQuery) -> Result<LogPage, GitError> {
        let rev = match &q.rev {
            Some(r) => check_rev(r)?.to_string(),
            None => "HEAD".to_string(),
        };
        if q.rev.is_none() && self.head().await?.unborn {
            return Ok(LogPage { commits: Vec::new(), has_more: false });
        }
        let limit = q.limit.max(1);
        let fetch = limit.saturating_add(1);
        let mut argv = args(&["log", LOG_FORMAT]);
        argv.push(OsString::from(format!("-n{fetch}")));
        argv.push(OsString::from(format!("--skip={}", q.offset)));
        argv.push(OsString::from("--date-order"));
        if let Some(author) = &q.author {
            argv.push(OsString::from("--fixed-strings"));
            argv.push(OsString::from("--regexp-ignore-case"));
            argv.push(OsString::from(format!("--author={author}")));
        }
        argv.push(OsString::from("--end-of-options"));
        argv.push(OsString::from(rev));
        if let Some(path) = &q.path {
            argv.push(OsString::from("--"));
            argv.push(OsString::from(check_rel_path(path)?));
        }
        let raw = self.run_ok(argv, None, false).await?;
        let mut commits: Vec<CommitInfo> =
            raw.stdout.split(|b| *b == 0x1e).filter_map(parse_record).collect();
        let has_more = commits.len() > limit as usize;
        commits.truncate(limit as usize);
        Ok(LogPage { commits, has_more })
    }
}

/// Parses one log record; a record with fewer than 7 fields is skipped.
fn parse_record(record: &[u8]) -> Option<CommitInfo> {
    let text = String::from_utf8_lossy(record);
    let fields: Vec<&str> = text.trim_start_matches('\n').split('\u{1f}').collect();
    if fields.len() < 7 {
        return None;
    }
    let parents = fields[1].split_whitespace().map(str::to_string).collect();
    let refs = fields[6]
        .split(", ")
        .filter(|r| !r.is_empty())
        .map(|r| r.strip_prefix("HEAD -> ").unwrap_or(r).to_string())
        .collect();
    Some(CommitInfo {
        oid: fields[0].trim().to_string(),
        parents,
        author_name: fields[2].to_string(),
        author_email: fields[3].to_string(),
        time_s: fields[4].trim().parse().unwrap_or(0),
        subject: fields[5].to_string(),
        refs,
    })
}

impl Repo {
    /// Commits that a reset from `HEAD` to `rev` would leave unreachable, plus the tracked dirty files a
    /// hard reset would overwrite. Changes nothing.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad revision; process errors otherwise.
    pub async fn reset_preview(&self, rev: &str, mode: ResetMode) -> Result<ResetPreview, GitError> {
        let rev = check_rev(rev)?;
        let mut argv = args(&["log", LOG_FORMAT, "-n", "50", "HEAD"]);
        argv.push(OsString::from("--not"));
        argv.push(OsString::from(rev));
        let raw = self.run_ok(argv, None, false).await?;
        let lost_commits =
            raw.stdout.split(|b| *b == 0x1e).filter_map(parse_record).take(PREVIEW_COMMITS).collect();
        let lost_files = match mode {
            ResetMode::Hard => {
                let out = self.run_ok(args(&["diff", "HEAD", "--name-only", "-z"]), None, false).await?;
                nul_names(&out.stdout)
            }
            ResetMode::Soft | ResetMode::Mixed => Vec::new(),
        };
        Ok(ResetPreview { lost_files, lost_commits })
    }

    /// Moves `HEAD` to `rev` as `git reset --soft|--mixed|--hard`.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad revision (for example one starting with `-`); process errors otherwise.
    pub async fn reset(&self, rev: &str, mode: ResetMode) -> Result<(), GitError> {
        let rev = check_rev(rev)?;
        let flag = match mode {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        };
        self.run_ok(args(&["reset", flag, "--end-of-options", rev]), None, true).await?;
        Ok(())
    }
}
