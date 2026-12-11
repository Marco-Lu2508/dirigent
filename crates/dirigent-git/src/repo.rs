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
/// One effective-config entry that can run a program (security rule 4).
///
/// Entries come from `git config --list --show-origin`, so values a repository pulls in through
/// `include.path` (or a conditional `includeIf.…`) are seen exactly like values written in `.git/config`.
/// Entries whose origin is the command line are the runner's own hardening flags and are never reported.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RiskyConfigEntry {
    /// The lower-case config key, for example `filter.x.clean`.
    pub key: String,
    /// The configured value; empty for a value-less (boolean) key.
    pub value: String,
}

/// Whether a git boolean value counts as true. `None` is a bare key (`[commit] gpgsign`), which git reads as true.
fn truthy(value: Option<&str>) -> bool {
    let Some(raw) = value else { return true };
    let text = raw.trim().to_ascii_lowercase();
    match text.as_str() {
        "true" | "yes" | "on" => true,
        "false" | "no" | "off" | "" => false,
        _ => text.parse::<i64>().is_ok_and(|n| n != 0),
    }
}

/// Whether the effective-config entry `key` (already lower-case) can cause git to run a program.
///
/// Covers the keys of security rule 4 plus the ones a prepared repository can hide behind an include:
/// `include.path` itself (it decides which other values git sees), the signing programs
/// (`gpg.*.program`, `gpg.program`) together with a truthy `commit.gpgsign`/`tag.gpgsign`, a shell alias
/// (`alias.*` whose value starts with `!` — a plain alias names another git command), and the external
/// transport (`protocol.ext.allow`).
fn is_risky_config_entry(key: &str, value: Option<&str>) -> bool {
    let text = value.unwrap_or("");
    match key {
        "include.path" | "core.fsmonitor" | "core.pager" | "core.hookspath" | "core.sshcommand"
        | "core.editor" | "core.askpass" | "core.gitproxy" | "sequence.editor" | "diff.external"
        | "gpg.program" | "credential.helper" | "protocol.ext.allow" => true,
        "commit.gpgsign" | "tag.gpgsign" => truthy(value),
        _ => {
            // The final dotted component decides the used-as-program kinds (filter clean/smudge, …).
            let last = key.rsplit('.').next().unwrap_or(key);
            (key.starts_with("includeif.") && last == "path")
                || (key.starts_with("filter.") && matches!(last, "clean" | "smudge" | "process"))
                || (key.starts_with("diff.") && matches!(last, "command" | "textconv"))
                || (key.starts_with("merge.") && last == "driver")
                || ((key.starts_with("mergetool.") || key.starts_with("difftool.")) && last == "cmd")
                || (key.starts_with("credential.") && last == "helper")
                || (key.starts_with("gpg.") && last == "program")
                || key.starts_with("pager.")
                || (key.starts_with("alias.") && text.trim_start().starts_with('!'))
        }
    }
}

/// Hex SHA-256 over the risky entries (`key=value` lines, in list order): the identity a trust confirmation
/// is bound to. Any change to a program-running value — added, removed or edited — changes the fingerprint,
/// so a confirmation given for one configuration never silently covers another.
#[must_use]
pub fn risky_fingerprint(entries: &[RiskyConfigEntry]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for entry in entries {
        hasher.update(entry.key.as_bytes());
        hasher.update(b"=");
        hasher.update(entry.value.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().iter().fold(String::with_capacity(64), |mut hex, b| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// Parses `git config --list --show-origin -z` output.
///
/// With `-z` every entry is two NUL-terminated fields: the origin (`file:…`, `command line:`), then
/// `key\nvalue` (or just `key` for a value-less entry). Command-line entries are skipped: they are the
/// runner's hardening flags (`-c core.fsmonitor=false` …), values the server itself chose, never the
/// repository's. Anything else — the local file, files pulled in by `include.path`, the worktree config,
/// the runner's generated global file — is repository-controlled input and is kept.
fn parse_effective_config(bytes: &[u8]) -> Vec<(String, Option<String>)> {
    let fields: Vec<&[u8]> = bytes.split(|b| *b == 0).collect();
    let mut entries = Vec::new();
    let mut chunks = fields.iter();
    while let Some(origin) = chunks.next() {
        let origin = String::from_utf8_lossy(origin);
        let Some(record) = chunks.next() else { break };
        if origin.starts_with("command line:") {
            continue;
        }
        let record = String::from_utf8_lossy(record);
        if record.is_empty() {
            continue;
        }
        match record.split_once('\n') {
            Some((key, value)) => entries.push((key.to_string(), Some(value.to_string()))),
            None => entries.push((record.into_owned(), None)),
        }
    }
    entries
}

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
    pub(crate) runner: Arc<GitRunner>,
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

    /// The runner that every call of this repository goes through.
    pub(crate) fn runner(&self) -> &Arc<GitRunner> {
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

    /// The effective-config entries that can run programs (security rule 4), in the order git lists them.
    ///
    /// The enumeration reads `git config --list --show-origin`, i.e. the configuration git itself would
    /// apply — including everything pulled in by `include.path`/`includeIf.…` — and filters it through
    /// [`is_risky_config_entry`]. A prepared repository therefore cannot hide a filter or a signing
    /// program behind an include the way a `--local` scan would miss. The runner's own hardening flags
    /// arrive with origin `command line:` and are excluded.
    ///
    /// # Errors
    /// Process errors, or a failed `git config`.
    pub async fn risky_config_entries(&self) -> Result<Vec<RiskyConfigEntry>, GitError> {
        let raw = self.raw(&["config", "--list", "--show-origin", "-z"]).await?;
        if raw.code != Some(0) {
            return Err(GitError::from_stderr("config", raw.code, &raw.stderr));
        }
        let mut entries: Vec<RiskyConfigEntry> = parse_effective_config(&raw.stdout)
            .into_iter()
            .filter_map(|(key, value)| {
                let key = key.to_ascii_lowercase();
                is_risky_config_entry(&key, value.as_deref())
                    .then(|| RiskyConfigEntry { key, value: value.unwrap_or_default() })
            })
            .collect();
        entries.sort();
        entries.dedup();
        Ok(entries)
    }

    /// Names of the config keys that can run programs (security rule 4), sorted and unique.
    ///
    /// # Errors
    /// Process errors, or a failed `git config` other than "no match".
    pub async fn risky_config(&self) -> Result<Vec<String>, GitError> {
        let entries = self.risky_config_entries().await?;
        let mut keys: Vec<String> = entries.into_iter().map(|entry| entry.key).collect();
        keys.sort();
        keys.dedup();
        Ok(keys)
    }

    /// Fingerprint of the current risky configuration ([`risky_fingerprint`] over
    /// [`Repo::risky_config_entries`]). A trust confirmation is bound to this value and revalidated
    /// against it before every write.
    ///
    /// # Errors
    /// The errors of [`Repo::risky_config_entries`].
    pub async fn trust_fingerprint(&self) -> Result<String, GitError> {
        Ok(risky_fingerprint(&self.risky_config_entries().await?))
    }

    /// Refuses when the effective configuration can run programs, naming the keys.
    ///
    /// The internal orchestration ports (task worktrees, approve-merge) have no server trust store to
    /// consult, so they use this stricter form: a write on a repository with program-running config
    /// does not run at all. The HTTP routes use their confirm-and-revalidate gate instead.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] naming up to five keys when the configuration is risky; the errors of
    /// [`Repo::risky_config_entries`] otherwise.
    pub async fn ensure_no_risky_config(&self) -> Result<(), GitError> {
        let keys = self.risky_config().await?;
        if keys.is_empty() {
            return Ok(());
        }
        let named: Vec<&str> = keys.iter().take(5).map(String::as_str).collect();
        let mut list = named.join(", ");
        if keys.len() > 5 {
            use std::fmt::Write as _;
            let _ = write!(list, " and {} more", keys.len() - 5);
        }
        Err(GitError::InvalidInput(format!(
            "repository config can run programs ({list}); refusing the write"
        )))
    }
}

/// The canonical path of the regular file `rel` under the canonical `root`, or an error when the file
/// escapes the root.
///
/// Confinement is decided on the canonicalised path, so an intermediate symlink (a directory inside the
/// repository that points outside it) is refused exactly like a final symlink: the canonical target must
/// lie inside `root` component-wise, and a symlinked final component is refused outright (its
/// `symlink_metadata` type is not a regular file). Callers read the returned canonical path, not the
/// joined one.
///
/// Residual TOCTOU: between this check and the caller's read, a concurrent writer sharing the workspace
/// can still swap a path component for a symlink. Closing that window fully needs descriptor-relative
/// traversal (`openat2` with `RESOLVE_BENEATH`); until then the check-then-read race for a hostile
/// in-workspace writer is a documented bound of these reads, narrowed here by reading the canonical path.
pub(crate) fn confined_regular_file(root: &Path, rel: &str) -> Result<PathBuf, GitError> {
    let full = root.join(rel);
    let meta = std::fs::symlink_metadata(&full)?;
    if !meta.file_type().is_file() {
        return Err(GitError::InvalidInput("path is not a regular file".into()));
    }
    let canonical = std::fs::canonicalize(&full)?;
    if !canonical.starts_with(root) {
        return Err(GitError::InvalidInput("path escapes the repository root".into()));
    }
    Ok(canonical)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_keys_cover_the_audit_vectors_and_benign_keys_pass() {
        // The include and signing vectors of the audit, plus the long-standing keys.
        for (key, value) in [
            ("include.path", Some("../shared.cfg")),
            ("includeif.gitdir:/repo/.path", Some("../shared.cfg")),
            ("gpg.program", Some("/tmp/evil.sh")),
            ("gpg.ssh.program", Some("/tmp/evil.sh")),
            ("gpg.x509.program", Some("/tmp/evil.sh")),
            ("commit.gpgsign", Some("true")),
            ("core.fsmonitor", Some("/tmp/evil")),
            ("core.pager", Some("evil")),
            ("core.hookspath", Some("/tmp/hooks")),
            ("diff.external", Some("/tmp/evil")),
            ("diff.x.command", Some("/tmp/evil")),
            ("diff.x.textconv", Some("/tmp/evil")),
            ("credential.helper", Some("evil")),
            ("credential.https://example.com.helper", Some("evil")),
            ("protocol.ext.allow", Some("always")),
            ("alias.zz", Some("!echo hi")),
            ("filter.x.clean", Some("evil")),
            ("filter.x.smudge", Some("evil")),
            ("filter.x.process", Some("evil")),
            ("merge.x.driver", Some("evil")),
            ("mergetool.x.cmd", Some("evil")),
            ("sequence.editor", Some("evil")),
            ("pager.branch", Some("evil")),
        ] {
            assert!(is_risky_config_entry(key, value), "{key} must be risky");
        }
        // A bare gpgsign key is git's boolean true.
        assert!(is_risky_config_entry("commit.gpgsign", None));
        // Benign keys, an explicitly unsigned commit and a plain (non-shell) alias are not risky.
        for (key, value) in [
            ("user.name", Some("T")),
            ("core.bare", Some("false")),
            ("commit.gpgsign", Some("false")),
            ("tag.gpgsign", Some("0")),
            ("alias.st", Some("status")),
            ("diff.x.binary", Some("true")),
            ("filter.x.required", Some("true")),
            ("protocol.https.allow", Some("always")),
        ] {
            assert!(!is_risky_config_entry(key, value), "{key} must not be risky");
        }
    }

    #[test]
    fn fingerprint_moves_with_the_entries() {
        let base = vec![RiskyConfigEntry { key: "filter.x.clean".into(), value: "touch a".into() }];
        let edited = vec![RiskyConfigEntry { key: "filter.x.clean".into(), value: "touch b".into() }];
        assert_ne!(risky_fingerprint(&base), risky_fingerprint(&edited));
        assert_ne!(risky_fingerprint(&base), risky_fingerprint(&[]));
        assert_eq!(risky_fingerprint(&base), risky_fingerprint(&base));
    }

    #[test]
    fn effective_config_parsing_skips_only_command_line_origins() {
        let raw = b"file:.git/config\0include.path\n../shared.cfg\0file:.git/../shared.cfg\0filter.x.clean\ntouch m\0command line:\0core.fsmonitor\nfalse\0file:.git/config\0commit.gpgsign\0";
        let parsed = parse_effective_config(raw);
        assert_eq!(
            parsed,
            [
                ("include.path".into(), Some("../shared.cfg".into())),
                ("filter.x.clean".into(), Some("touch m".into())),
                ("commit.gpgsign".into(), None),
            ]
        );
    }
}
