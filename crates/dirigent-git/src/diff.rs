//! Diffs of a working tree, a commit, a stash, and blob reads.
//!
//! Every diff is produced by the git CLI with `--no-ext-diff --no-textconv`, so repository config cannot run
//! a program. Lists are merged per path; a single file is parsed by `dirigent_diff::parse_patch`.

mod args;
mod blob;
mod parse;
mod scope;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;

use dirigent_diff::patch::{PatchLimits, parse_patch};
use dirigent_types::diff::{DiffFileEntry, DiffFiles, FileDiff, FileStatus};
use dirigent_types::git::DiffScope;
use sha2::{Digest, Sha256};

use crate::error::GitError;
use crate::paths::check_rel_path;
use crate::repo::Repo;
use crate::runner::{RawOutput, RunSpec};

use parse::Rec;
use scope::Part;

/// Most files one listing reports; a longer list is cut and marked `truncated`.
const MAX_FILES: usize = 5_000;
/// Largest patch of one file read from git, in bytes.
const MAX_PATCH_BYTES: usize = 8 * 1024 * 1024;
/// Most hunk lines parsed from one file.
const MAX_LINES: usize = 50_000;

/// Options of a diff request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffQuery {
    /// Context lines around each change, passed as `-U<context>`.
    pub context: u32,
    /// Hides whitespace-only changes (`-w`).
    pub ignore_whitespace: bool,
}

/// Argument vector of one planned git run.
fn argv_of(part: &Part, opts: DiffQuery, numstat: bool, paths: &[String]) -> Vec<OsString> {
    match part {
        Part::Revs { pre, revs } => args::revisions(opts, pre, revs, paths, numstat),
        Part::Untracked(path) => args::untracked(opts, path, numstat),
    }
}

/// Untracked runs exit with 1 when the file differs from nothing, which is their normal answer.
fn exit_one_is_normal(part: &Part) -> bool {
    matches!(part, Part::Untracked(_))
}

/// Converts a parsed record into a wire entry.
fn entry_of(rec: Rec) -> DiffFileEntry {
    DiffFileEntry {
        path: rec.path,
        old_path: rec.old_path,
        status: rec.status,
        binary: rec.binary,
        additions: rec.additions,
        deletions: rec.deletions,
    }
}

/// Lower-case hex SHA-256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

impl Repo {
    /// Runs one git diff command and returns its raw output. Only exit 0 (and exit 1 for untracked runs) is success.
    async fn run_diff(&self, argv: &[OsString], allow_one: bool, max: usize) -> Result<RawOutput, GitError> {
        let spec = RunSpec {
            timeout: self.runner.config().read_timeout,
            stdin: None,
            max_stdout: max,
            read_only: true,
            env: Vec::new(),
        };
        let raw = self.runner.run(self.root(), argv, spec).await?;
        match raw.code {
            Some(0) => Ok(raw),
            Some(1) if allow_one => Ok(raw),
            _ => Err(GitError::from_stderr("diff", raw.code, &raw.stderr)),
        }
    }

    /// Files changed in `scope`, with per-file counts and totals. Untracked files appear as added in the work tree.
    ///
    /// Capped at 5,000 files (`truncated`); totals sum the returned entries.
    ///
    /// # Errors
    /// [`GitError::TooLarge`] when a listing exceeds the output cap; validation and process errors.
    pub async fn diff_files(&self, scope: &DiffScope, opts: &DiffQuery) -> Result<DiffFiles, GitError> {
        let parts = scope::plan(self, scope).await?;
        self.diff_files_from_plan(&parts, opts).await
    }

    /// Collects the changed-file listing for an already-planned `parts` list so `diff_file` does not re-run
    /// `scope::plan` (and its `ls-files --others` / `rev-list` child processes) twice.
    async fn diff_files_from_plan(&self, parts: &[Part], opts: &DiffQuery) -> Result<DiffFiles, GitError> {
        let mut by_path: BTreeMap<String, DiffFileEntry> = BTreeMap::new();
        let mut truncated = false;
        for part in parts {
            if by_path.len() >= MAX_FILES {
                truncated = true;
                break;
            }
            let argv = argv_of(part, *opts, true, &[]);
            let raw = self.run_diff(&argv, exit_one_is_normal(part), self.runner.config().max_output).await?;
            if raw.truncated {
                return Err(GitError::TooLarge);
            }
            let mut recs = parse::records(&raw.stdout);
            // An empty untracked file has no diff output, but it is still a new file.
            if let (Part::Untracked(path), true) = (part, recs.is_empty()) {
                recs.push(Rec {
                    path: path.clone(),
                    old_path: None,
                    status: FileStatus::Added,
                    additions: 0,
                    deletions: 0,
                    binary: false,
                });
            }
            for rec in recs {
                if by_path.contains_key(&rec.path) {
                    continue;
                }
                if by_path.len() >= MAX_FILES {
                    truncated = true;
                    break;
                }
                by_path.insert(rec.path.clone(), entry_of(rec));
            }
        }
        let files: Vec<DiffFileEntry> = by_path.into_values().collect();
        let total_additions = files.iter().fold(0u32, |sum, f| sum.saturating_add(f.additions));
        let total_deletions = files.iter().fold(0u32, |sum, f| sum.saturating_add(f.deletions));
        Ok(DiffFiles { files, truncated, total_additions, total_deletions })
    }

    /// The text diff of one file in `scope`. `token` is the SHA-256 of the raw git output.
    ///
    /// A rename is diffed with both its paths, so git sees both sides. Output is capped at 8 MiB; a cut file has
    /// `truncated` set. Parsing keeps at most 50,000 hunk lines.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad path or when the path has no change in `scope`;
    /// [`GitError::TooLarge`] when the file listing is cut before the path is found.
    pub async fn diff_file(
        &self,
        scope: &DiffScope,
        path: &str,
        opts: &DiffQuery,
    ) -> Result<FileDiff, GitError> {
        check_rel_path(path)?;
        let parts = scope::plan(self, scope).await?;
        let listing = self.diff_files_from_plan(&parts, opts).await?;
        let Some(entry) =
            listing.files.iter().find(|e| e.path == path || e.old_path.as_deref() == Some(path))
        else {
            if listing.truncated {
                return Err(GitError::TooLarge);
            }
            return Err(GitError::InvalidInput("no changes for that path".into()));
        };
        let pathspecs: Vec<String> =
            std::iter::once(entry.path.clone()).chain(entry.old_path.clone()).collect();

        let mut bytes = Vec::new();
        let mut cut = false;
        for part in &parts {
            // Only the untracked run of the requested file; other untracked files are not part of this diff.
            if let Part::Untracked(p) = part
                && *p != entry.path
            {
                continue;
            }
            let argv = argv_of(part, *opts, false, &pathspecs);
            let raw = self.run_diff(&argv, exit_one_is_normal(part), MAX_PATCH_BYTES).await?;
            cut |= raw.truncated;
            bytes.extend_from_slice(&raw.stdout);
        }

        let text = String::from_utf8_lossy(&bytes);
        let parsed = parse_patch(&text, &PatchLimits { max_files: 1, max_lines: MAX_LINES })
            .map_err(|_| GitError::Unsupported("unreadable diff output".into()))?;
        let lines_cut = parsed.truncated;
        let mut file = parsed
            .files
            .into_iter()
            .next()
            .ok_or_else(|| GitError::InvalidInput("no changes for that path".into()))?;
        file.truncated |= cut || lines_cut;
        file.token = sha256_hex(&bytes);
        Ok(file)
    }
}
