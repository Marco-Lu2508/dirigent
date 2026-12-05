//! The git runner: one per server, holding the configuration, the process limit and the call path.
//!
//! Every git process is started here with the hardened environment, flags and process group of
//! security rules 4 and 5 (see `docs/plans/P2-git-4.md`). No shell is ever involved.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::config::GitConfig;
use crate::error::GitError;

/// Stderr is kept up to this many bytes; the rest is drained and dropped.
const MAX_STDERR: usize = 64 * 1024;

/// Per-call parameters of one git process.
#[derive(Debug)]
pub(crate) struct RunSpec {
    /// Kill the whole process group after this long.
    pub timeout: Duration,
    /// Bytes written to stdin, then stdin is closed. `None` means stdin is null.
    pub stdin: Option<Vec<u8>>,
    /// Stdout bytes kept; more is drained and dropped, and `truncated` is set.
    pub max_stdout: usize,
    /// Read-only calls set `GIT_OPTIONAL_LOCKS=0` so they never take the index lock.
    pub read_only: bool,
    /// Extra environment entries, applied last. Only `GIT_INDEX_FILE` is accepted.
    pub env: Vec<(OsString, OsString)>,
}

/// Result of one git process. A non-zero exit code is not an error here; callers decide.
#[derive(Debug)]
pub(crate) struct RawOutput {
    /// Standard output, cut at `max_stdout`.
    pub stdout: Vec<u8>,
    /// Standard error, cut at 64 KiB, with URL credentials removed.
    pub stderr: String,
    /// Exit code, `None` when killed by a signal.
    pub code: Option<i32>,
    /// True when stdout was longer than `max_stdout`.
    pub truncated: bool,
}

/// Runs git with the settings of one [`GitConfig`]. Share it through the returned `Arc`.
#[derive(Debug)]
pub struct GitRunner {
    /// Settings given to [`GitRunner::new`]; `run_hooks` and `trust_foreign_owner` are read from `policy`.
    cfg: GitConfig,
    /// Live `(run_hooks, trust_foreign_owner)`, replaced by [`GitRunner::set_policy`].
    policy: RwLock<(bool, bool)>,
    /// Bounds the number of git processes running at the same time.
    slots: Semaphore,
}

impl GitRunner {
    /// Creates a runner for `cfg`. At least one process slot is always available.
    ///
    /// Creates `cfg.home` (mode 0700) and its `.gitconfig`. A failure there is logged, not returned,
    /// because the constructor is infallible; git then runs without the defaults that file sets.
    #[must_use]
    pub fn new(cfg: GitConfig) -> Arc<GitRunner> {
        if let Err(e) = write_home(&cfg.home) {
            tracing::warn!(target: "git", "could not prepare git home: {e}");
        }
        let slots = Semaphore::new(cfg.max_concurrent.max(1));
        let policy = RwLock::new((cfg.run_hooks, cfg.trust_foreign_owner));
        Arc::new(GitRunner { cfg, policy, slots })
    }

    /// The settings the runner was created with.
    #[must_use]
    pub fn config(&self) -> &GitConfig {
        &self.cfg
    }

    /// Replaces the hook and owner policy for calls started afterwards; running calls keep the old one.
    pub fn set_policy(&self, run_hooks: bool, trust_foreign_owner: bool) {
        // A poisoned lock still holds the last written pair of plain booleans, so it is safe to overwrite.
        let mut guard = match self.policy.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = (run_hooks, trust_foreign_owner);
    }

    fn policy(&self) -> (bool, bool) {
        match self.policy.read() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// Runs `git <leading flags> <args>` in `cwd` and returns its output.
    ///
    /// # Errors
    /// [`GitError::NotInstalled`] when the program cannot be started, [`GitError::Timeout`] when the
    /// process group was killed, [`GitError::InvalidInput`] for a forbidden `spec.env` key, and
    /// [`GitError::Io`] for pipe failures.
    pub(crate) async fn run(
        &self,
        cwd: &Path,
        args: &[OsString],
        spec: RunSpec,
    ) -> Result<RawOutput, GitError> {
        let (run_hooks, trust_foreign_owner) = self.policy();
        for (key, _) in &spec.env {
            if key.as_os_str() != OsStr::new("GIT_INDEX_FILE") {
                return Err(GitError::InvalidInput("environment key not allowed".into()));
            }
        }
        if !cwd.is_dir() {
            return Err(GitError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "working directory is missing",
            )));
        }
        let _permit =
            self.slots.acquire().await.map_err(|_| GitError::Io(std::io::Error::other("runner closed")))?;

        let command_name = subcommand(args);
        let mut cmd = Command::new(&self.cfg.program);
        cmd.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        if let Some(tmp) = std::env::var_os("TMPDIR") {
            cmd.env("TMPDIR", tmp);
        }
        cmd.env("HOME", &self.cfg.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.cfg.home.join(".gitconfig"))
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "false")
            .env("GIT_PAGER", "cat")
            .env("GIT_EDITOR", "true")
            .env("GIT_LITERAL_PATHSPECS", "1");
        if spec.read_only {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        for (key, value) in &spec.env {
            cmd.env(key, value);
        }

        cmd.args(hardening_flags(cwd, run_hooks, trust_foreign_owner));
        cmd.args(args);
        cmd.current_dir(cwd)
            .process_group(0)
            .kill_on_drop(true)
            .stdin(if spec.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GitError::NotInstalled,
            _ => GitError::Io(e),
        })?;
        let pid = child.id();
        let stdin_pipe = child.stdin.take();
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let max_stdout = spec.max_stdout;
        let stdin_bytes = spec.stdin;
        let collect = async {
            // Input is fed while output is read, so a child that fills its stdout cannot block the write.
            let feed = write_input(stdin_pipe, stdin_bytes);
            let out = read_capped(stdout_pipe, max_stdout);
            let err = read_capped(stderr_pipe, MAX_STDERR);
            let ((), (stdout, truncated), (err_bytes, _)) = tokio::join!(feed, out, err);
            let status = child.wait().await?;
            Ok::<_, std::io::Error>((stdout, truncated, err_bytes, status.code()))
        };
        match tokio::time::timeout(spec.timeout, Box::pin(collect)).await {
            Ok(Ok((stdout, truncated, err_bytes, code))) => Ok(RawOutput {
                stdout,
                stderr: crate::paths::redact_url(&String::from_utf8_lossy(&err_bytes)),
                code,
                truncated,
            }),
            Ok(Err(e)) => Err(GitError::Io(e)),
            Err(_) => {
                if let Some(pid) = pid {
                    kill_group(pid);
                }
                Err(GitError::Timeout { command: command_name })
            }
        }
    }
}

/// Contents of the generated `.gitconfig`: defaults only, nothing that runs programs.
const HOME_GITCONFIG: &str = "[init]\n\tdefaultBranch = main\n[advice]\n\tdetachedHead = false\n";

/// Creates the git home directory (mode 0700) and writes its `.gitconfig`.
fn write_home(home: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(home)?;
    std::fs::write(home.join(".gitconfig"), HOME_GITCONFIG)
}

/// Flags placed before the caller's arguments (security rules 4 and 5).
fn hardening_flags(cwd: &Path, run_hooks: bool, trust_foreign_owner: bool) -> Vec<OsString> {
    let mut flags: Vec<OsString> = [
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.pager=cat",
        "-c",
        "diff.external=",
        "-c",
        "credential.helper=",
        "-c",
        "protocol.ext.allow=never",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    if !run_hooks {
        flags.extend(["-c", "core.hooksPath=/dev/null"].iter().map(OsString::from));
    }
    if trust_foreign_owner {
        flags.push(OsString::from("-c"));
        let mut safe = OsString::from("safe.directory=");
        safe.push(cwd.as_os_str());
        flags.push(safe);
    }
    flags
}

/// The first argument that is not a `-c`/`-C` pair or another flag: the subcommand name.
pub(crate) fn subcommand(args: &[OsString]) -> String {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        let text = arg.to_string_lossy();
        if text == "-c" || text == "-C" {
            skip_next = true;
            continue;
        }
        if !text.starts_with('-') {
            return text.into_owned();
        }
    }
    String::new()
}

/// Writes the call's stdin and closes it. A child that exits early closes the pipe; that is not an error here.
async fn write_input(pipe: Option<tokio::process::ChildStdin>, input: Option<Vec<u8>>) {
    let (Some(mut pipe), Some(bytes)) = (pipe, input) else {
        return;
    };
    let _ = pipe.write_all(&bytes).await;
    let _ = pipe.shutdown().await;
}

/// Reads at most `cap` bytes; the rest is drained so the child never blocks on a full pipe.
async fn read_capped<R: AsyncRead + Unpin>(pipe: Option<R>, cap: usize) -> (Vec<u8>, bool) {
    let Some(mut pipe) = pipe else {
        return (Vec::new(), false);
    };
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut buf = vec![0u8; 8192];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                if room > 0 {
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
                if n > room {
                    truncated = true;
                }
            }
        }
    }
    (kept, truncated)
}

/// Sends SIGKILL to every process of the group led by `pid`.
fn kill_group(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}
