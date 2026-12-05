//! Repository handle: opening, initialising and identifying a repository.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_types::git::HeadInfo;

use crate::error::GitError;
use crate::paths::check_ref_name;
use crate::runner::{GitRunner, RawOutput, RunSpec, subcommand};

/// Oldest git this crate supports, as (major, minor).
const MIN_VERSION: (u32, u32) = (2, 36);
/// The same minimum for error messages.
const MIN_VERSION_TEXT: &str = "2.36";
/// Config keys that can run programs (security rule 4). Git lower-cases section and key names in output.
const RISKY_KEYS: &str = r"^(filter\..*\.(clean|smudge|process)|core\.(hookspath|sshcommand|fsmonitor|editor|pager|askpass)|diff\..*\.(command|textconv)|merge\..*\.driver|credential\.helper|alias\..*)$";

/// Version of the installed git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitVersion {
    /// Major version number.
    pub major: u32,
    /// Minor version number.
    pub minor: u32,
    /// Patch version number, 0 when git printed none.
    pub patch: u32,
    /// The version token as git printed it, for example `2.47.3`.
    pub text: String,
}

/// A git work tree whose top-level directory is `root`. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Repo {
    root: PathBuf,
    runner: Arc<GitRunner>,
}

/// Read-only call parameters from the runner's configuration.
pub(crate) fn read_spec(runner: &GitRunner) -> RunSpec {
    RunSpec {
        timeout: runner.config().read_timeout,
        stdin: None,
        max_stdout: runner.config().max_output,
        read_only: true,
        env: Vec::new(),
    }
}

/// Call parameters for commands that write to the repository.
pub(crate) fn write_spec(runner: &GitRunner) -> RunSpec {
    RunSpec {
        timeout: runner.config().write_timeout,
        stdin: None,
        max_stdout: runner.config().max_output,
        read_only: false,
        env: Vec::new(),
    }
}

/// Converts string arguments into the argument vector the runner takes.
pub(crate) fn args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

/// Parses `git version 2.47.3` or `git version 2.39.5 (Apple Git-154)`.
fn parse_version(text: &str) -> Option<GitVersion> {
    let token = text.split_whitespace().nth(2)?;
    let mut parts = token.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some(GitVersion { major, minor, patch, text: token.to_string() })
}

impl Repo {
    /// Opens the repository whose top-level directory is exactly `root`.
    ///
    /// A subdirectory of a repository, or a directory that is not inside one, is `NotARepo`.
    ///
    /// # Errors
    /// [`GitError::NotARepo`], [`GitError::Dubious`], [`GitError::NotInstalled`] or a process error.
    pub async fn open(runner: &Arc<GitRunner>, root: &Path) -> Result<Repo, GitError> {
        let canonical = std::fs::canonicalize(root).map_err(|_| GitError::NotARepo)?;
        let repo = Repo { root: canonical.clone(), runner: Arc::clone(runner) };
        let top = repo.out(&["rev-parse", "--show-toplevel"], read_spec(runner)).await?;
        let top_text = String::from_utf8_lossy(&top.stdout).trim_end().to_string();
        let top_path = std::fs::canonicalize(&top_text).map_err(|_| GitError::NotARepo)?;
        if top_path != canonical {
            return Err(GitError::NotARepo);
        }
        Ok(repo)
    }

    /// Creates a repository at `root` (the directory is created when missing) with branch
    /// `initial_branch`, or `main`.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a bad branch name, otherwise the errors of `git init`.
    pub async fn init(
        runner: &Arc<GitRunner>,
        root: &Path,
        initial_branch: Option<&str>,
    ) -> Result<Repo, GitError> {
        let branch = check_ref_name(initial_branch.unwrap_or("main"))?.to_string();
        std::fs::create_dir_all(root)?;
        let canonical = std::fs::canonicalize(root)?;
        let repo = Repo { root: canonical, runner: Arc::clone(runner) };
        let flag = format!("--initial-branch={branch}");
        repo.out(&["init", "-q", flag.as_str()], write_spec(runner)).await?;
        Ok(repo)
    }

    /// The canonical top-level directory of the work tree.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The runner this handle was opened with; crate-internal operations build their own call specs from it.
    pub(crate) fn runner(&self) -> &GitRunner {
        &self.runner
    }

    /// Runs `git <args>` with the repository as working directory. A non-zero exit becomes an error
    /// classified by [`GitError::from_stderr`].
    pub(crate) async fn out(&self, items: &[&str], spec: RunSpec) -> Result<RawOutput, GitError> {
        let argv = args(items);
        let raw = self.runner.run(&self.root, &argv, spec).await?;
        if raw.code == Some(0) {
            return Ok(raw);
        }
        Err(GitError::from_stderr(&subcommand(&argv), raw.code, &raw.stderr))
    }

    /// Runs `git <items>` in the repository and returns the raw result, whatever the exit code.
    async fn raw(&self, items: &[&str]) -> Result<RawOutput, GitError> {
        self.runner.run(&self.root, &args(items), read_spec(&self.runner)).await
    }

    /// Checks a branch name with `git check-ref-format`, after the lexical rules of [`check_ref_name`].
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when the name fails either check.
    pub async fn valid_branch_name(&self, name: &str) -> Result<(), GitError> {
        check_ref_name(name)?;
        let full = format!("refs/heads/{name}");
        let raw = self.raw(&["check-ref-format", full.as_str()]).await?;
        if raw.code == Some(0) {
            Ok(())
        } else {
            Err(GitError::InvalidInput("branch name rejected by git".into()))
        }
    }

    /// The state of `HEAD`: branch name, object id, and whether it is detached or unborn.
    ///
    /// Upstream, ahead and behind are not read here; the status call of the next task reports them.
    ///
    /// # Errors
    /// Process errors only; a missing `HEAD` target is reported as an unborn branch.
    pub async fn head(&self) -> Result<HeadInfo, GitError> {
        let sym = self.raw(&["symbolic-ref", "-q", "--short", "HEAD"]).await?;
        let branch = (sym.code == Some(0)).then(|| text(&sym.stdout));
        let rev = self.raw(&["rev-parse", "--verify", "-q", "HEAD"]).await?;
        let oid = (rev.code == Some(0)).then(|| text(&rev.stdout));
        Ok(HeadInfo {
            detached: branch.is_none() && oid.is_some(),
            unborn: branch.is_some() && oid.is_none(),
            branch,
            oid,
            upstream: None,
            ahead: None,
            behind: None,
        })
    }

    /// Names of the config keys that can run programs (security rule 4), sorted and unique.
    ///
    /// # Errors
    /// Process errors, or a failed `git config` other than "no match".
    pub async fn risky_config(&self) -> Result<Vec<String>, GitError> {
        let raw = self.raw(&["config", "--local", "--get-regexp", RISKY_KEYS]).await?;
        match raw.code {
            Some(1) => return Ok(Vec::new()),
            Some(0) => {}
            _ => return Err(GitError::from_stderr("config", raw.code, &raw.stderr)),
        }
        let mut keys: Vec<String> = String::from_utf8_lossy(&raw.stdout)
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .map(str::to_string)
            .collect();
        keys.sort();
        keys.dedup();
        Ok(keys)
    }
}

/// Trimmed UTF-8 text of git output.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_string()
}

/// Version of the installed git, from `git version`. Fails below the minimum this crate supports.
///
/// # Errors
/// [`GitError::NotInstalled`] when git cannot start, [`GitError::TooOld`] below 2.36,
/// [`GitError::Unsupported`] when the output is not a version line.
pub async fn git_version(runner: &GitRunner) -> Result<GitVersion, GitError> {
    let raw = runner.run(&runner.config().home, &args(&["version"]), read_spec(runner)).await?;
    if raw.code != Some(0) {
        return Err(GitError::from_stderr("version", raw.code, &raw.stderr));
    }
    let line = text(&raw.stdout);
    let version = parse_version(&line)
        .ok_or_else(|| GitError::Unsupported("unrecognised git version output".into()))?;
    if (version.major, version.minor) < MIN_VERSION {
        return Err(GitError::TooOld { found: version.text, needed: MIN_VERSION_TEXT });
    }
    Ok(version)
}
