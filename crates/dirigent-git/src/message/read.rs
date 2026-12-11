//! The git read behind the commit-message prompt: staged changes, or some paths against `HEAD`,
//! plus the recent subjects. The real index is never written.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dirigent_diff::patch::{PatchLimits, parse_patch};
use dirigent_types::diff::FileDiff;

use super::{MessageFile, MessageInputOwned};
use crate::error::GitError;
use crate::paths::check_rel_path;
use crate::repo::{Repo, args, read_spec, write_spec};
use crate::runner::RunSpec;

/// The empty tree of git's object format, the old side of a repository without commits.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Most recent subjects read for the style examples.
const SUBJECT_COUNT: &str = "-20";
/// Diff options shared by both reads: no colour, no external or text conversion, rename detection.
const DIFF_OPTS: [&str; 5] = ["--no-color", "--no-ext-diff", "--no-textconv", "-M", "-U3"];

impl Repo {
    /// Reads what the commit-message prompt needs: the staged changes, or with `paths` the changes of
    /// those paths against `HEAD` (untracked ones as whole new files), plus the last 20 subjects.
    ///
    /// With `paths`, a temporary copy of the index is used through `GIT_INDEX_FILE`; the real index
    /// is not modified.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path, [`GitError::TooLarge`] when the diff exceeds the
    /// output cap, otherwise the process errors of the git runs.
    pub async fn message_input(&self, paths: Option<&[String]>) -> Result<MessageInputOwned, GitError> {
        let head = self.head().await?;
        let diff_text = match paths {
            None => self.staged_diff_text().await?,
            Some(paths) => self.paths_diff_text(paths, head.unborn).await?,
        };
        let files = files_of(&diff_text)?;
        let recent_subjects = self.recent_subjects().await?;
        Ok(MessageInputOwned { branch: head.branch, files, recent_subjects })
    }

    /// `git diff --cached` as text.
    async fn staged_diff_text(&self) -> Result<String, GitError> {
        let mut argv = vec![OsString::from("diff")];
        argv.extend(DIFF_OPTS.iter().map(OsString::from));
        argv.push(OsString::from("--cached"));
        self.read_text(argv, Vec::new()).await
    }

    /// The diff of `paths` against `HEAD` (or the empty tree), computed on a temporary index copy.
    async fn paths_diff_text(&self, paths: &[String], unborn: bool) -> Result<String, GitError> {
        for path in paths {
            check_rel_path(path)?;
        }
        let temp = TempIndex::copy_from(self).await?;
        let env = vec![(OsString::from("GIT_INDEX_FILE"), temp.path.clone().into_os_string())];
        // Intent-to-add makes untracked paths show as whole new files; tracked paths are unaffected.
        let mut add = vec![OsString::from("add"), OsString::from("-N"), OsString::from("--")];
        add.extend(paths.iter().map(OsString::from));
        self.run_with(add, env.clone(), write_spec(&self.runner)).await?;
        let old = if unborn { EMPTY_TREE.to_string() } else { "HEAD".to_string() };
        let mut argv = vec![OsString::from("diff")];
        argv.extend(DIFF_OPTS.iter().map(OsString::from));
        argv.push(OsString::from(old));
        argv.push(OsString::from("--"));
        argv.extend(paths.iter().map(OsString::from));
        self.read_text(argv, env).await
    }

    /// The last 20 subjects, newest first; empty when there is no commit yet.
    async fn recent_subjects(&self) -> Result<Vec<String>, GitError> {
        let argv = vec![OsString::from("log"), OsString::from(SUBJECT_COUNT), OsString::from("--format=%s")];
        match self.run_with(argv, Vec::new(), read_spec(&self.runner)).await {
            Ok(raw) => Ok(String::from_utf8_lossy(&raw.stdout)
                .lines()
                .map(str::to_string)
                .filter(|s| !s.is_empty())
                .collect()),
            Err(GitError::Failed { .. }) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// Runs a read-only git command with `env` and returns its standard output as text.
    async fn read_text(
        &self,
        argv: Vec<OsString>,
        env: Vec<(OsString, OsString)>,
    ) -> Result<String, GitError> {
        let raw = self.run_with(argv, env, read_spec(&self.runner)).await?;
        if raw.truncated {
            return Err(GitError::TooLarge);
        }
        Ok(String::from_utf8_lossy(&raw.stdout).into_owned())
    }

    /// Runs `git <argv>` in the repository with `spec`' settings and `env` applied, failing on non-zero exit.
    async fn run_with(
        &self,
        argv: Vec<OsString>,
        env: Vec<(OsString, OsString)>,
        mut spec: RunSpec,
    ) -> Result<crate::runner::RawOutput, GitError> {
        spec.env = env;
        let raw = self.runner.run(self.root(), &argv, spec).await?;
        if raw.code == Some(0) {
            return Ok(raw);
        }
        let command = crate::runner::subcommand(&argv);
        Err(GitError::from_stderr(&command, raw.code, &raw.stderr))
    }
}

/// A copy of the real index in the temporary directory, removed when dropped.
struct TempIndex {
    path: PathBuf,
}

impl TempIndex {
    /// Copies `.git/index` of `repo` (or nothing when the repository has no index yet).
    ///
    /// The copy is created exclusively (`create_new`): a symlink pre-planted at the candidate name in the
    /// shared temporary directory is never followed, the next candidate is tried instead.
    async fn copy_from(repo: &Repo) -> Result<TempIndex, GitError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let rel = {
            let raw = repo
                .run_with(args(&["rev-parse", "--git-path", "index"]), Vec::new(), read_spec(&repo.runner))
                .await?;
            String::from_utf8_lossy(&raw.stdout).trim_end().to_string()
        };
        let source = repo.root().join(rel);
        if !source.exists() {
            let path =
                std::env::temp_dir().join(format!("dirigent-msg-index-{}-{nanos}", std::process::id()));
            return Ok(TempIndex { path });
        }
        let bytes = std::fs::read(&source)?;
        for _ in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "dirigent-msg-index-{}-{nanos}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            ));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    if let Err(e) = file.write_all(&bytes) {
                        let _ = std::fs::remove_file(&path);
                        return Err(GitError::Io(e));
                    }
                    return Ok(TempIndex { path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(GitError::Io(e)),
            }
        }
        Err(GitError::InvalidInput("could not create a temporary index".into()))
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Splits diff output into one section per file, parses each file and pairs it with its section.
fn files_of(text: &str) -> Result<Vec<MessageFile>, GitError> {
    let limits = PatchLimits { max_files: 20_000, max_lines: 2_000_000 };
    let parsed =
        parse_patch(text, &limits).map_err(|_| GitError::Unsupported("unreadable diff output".into()))?;
    let sections = sections_of(text);
    Ok(parsed
        .files
        .iter()
        .enumerate()
        .map(|(i, file)| message_file(file, sections.get(i).copied()))
        .collect())
}

/// One file of the prompt from its parsed diff and its own patch text.
fn message_file(file: &FileDiff, section: Option<&str>) -> MessageFile {
    let patch = section.filter(|_| !file.binary && !file.submodule).map(str::to_string);
    MessageFile {
        path: file.path.clone(),
        status: file.status,
        additions: file.additions,
        deletions: file.deletions,
        patch,
    }
}

/// The text of each `diff --git` section of `text`, in order.
fn sections_of(text: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(k, &start)| {
            let end = starts.get(k + 1).copied().unwrap_or(text.len());
            &text[start..end]
        })
        .collect()
}
