//! External converters as child processes: a cleared environment with a fixed PATH, no stdin, a private working
//! directory that is removed afterwards, a time limit and a capped stdout. The child is killed when the limit passes.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::error::DocsError;
use crate::limits::MAX_OUTPUT;

/// `PATH` given to every child. It is fixed, never inherited from the server.
pub const CHILD_PATH: &str = "/usr/bin:/bin";

/// Grace period for the captured stdout after the child has exited.
const DRAIN: Duration = Duration::from_secs(1);

/// How often the child's state is polled while waiting.
const POLL: Duration = Duration::from_millis(10);

/// The external converters that exist on this host. A `None` field means the tool is absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    /// Absolute path of `pdftotext`, if found.
    pub pdftotext: Option<PathBuf>,
    /// Absolute path of `pdftoppm`, if found.
    pub pdftoppm: Option<PathBuf>,
}

impl Tools {
    /// Looks for both tools in the directories of `path_var` (the server's `PATH`).
    #[must_use]
    pub fn from_path(path_var: Option<&OsStr>) -> Self {
        Self { pdftotext: find_tool("pdftotext", path_var), pdftoppm: find_tool("pdftoppm", path_var) }
    }

    /// No converter at all; every external path returns [`DocsError::Unavailable`].
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }
}

/// The first regular file called `name` in the directories of `path_var`, or `None`.
#[must_use]
pub fn find_tool(name: &str, path_var: Option<&OsStr>) -> Option<PathBuf> {
    let path_var = path_var?;
    std::env::split_paths(path_var).map(|dir| dir.join(name)).find(|candidate| candidate.is_file())
}

/// A private directory under the temporary area, removed when the value is dropped.
#[derive(Debug)]
pub struct WorkDir {
    path: PathBuf,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

impl WorkDir {
    /// Creates a new empty directory with a unique name.
    ///
    /// # Errors
    ///
    /// [`DocsError::Io`] with the kind of the failure.
    pub fn new() -> Result<Self, DocsError> {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("dirigent-docs-{}-{nanos}-{n}", std::process::id()));
        std::fs::create_dir(&path).map_err(|e| DocsError::Io(e.kind()))?;
        Ok(Self { path })
    }

    /// The directory itself.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Runs `exe` with `args` in `work` and returns its stdout, at most [`MAX_OUTPUT`] bytes.
///
/// # Errors
///
/// [`DocsError::Timeout`] when the child runs past `timeout` (it is killed first), [`DocsError::ConverterFailed`] for a
/// non-zero exit, [`DocsError::TooLarge`] when the output is over [`MAX_OUTPUT`], [`DocsError::Io`] otherwise.
pub fn run_tool(exe: &Path, args: &[&str], work: &Path, timeout: Duration) -> Result<Vec<u8>, DocsError> {
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(work)
        .env_clear()
        .env("PATH", CHILD_PATH)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| DocsError::Io(e.kind()))?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(DocsError::Io(std::io::ErrorKind::BrokenPipe));
    };
    let (tx, rx) = mpsc::channel();
    // The reader is detached on purpose: a grandchild that kept the pipe open must not hold up the timeout.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(DocsError::Timeout);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(DocsError::Io(e.kind()));
            }
        }
    };
    let out = rx.recv_timeout(DRAIN).map_err(|_| DocsError::Io(std::io::ErrorKind::TimedOut))?;
    if !status.success() {
        return Err(DocsError::ConverterFailed);
    }
    if out.len() > MAX_OUTPUT {
        return Err(DocsError::TooLarge);
    }
    Ok(out)
}
