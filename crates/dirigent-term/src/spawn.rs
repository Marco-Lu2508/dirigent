//! PTY spawn: starts a program as a session leader with a fixed size and environment.
//!
//! The program is executed directly, never through a shell. The child calls `setsid`, so its process group id
//! equals its pid: [`PtyChild::signal_group`] reaches every process the child started, including background jobs.

use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;

use dirigent_types::TermSize;
use rustix::io::Errno;
use rustix::process::{Pid, Signal};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::error::TermError;

/// Size in bytes of the buffer the session actor reads PTY output into.
pub const OUTPUT_CHUNK: usize = 16 * 1024;

/// What to run. The environment is cleared before `env` is applied, so the child sees nothing else.
#[derive(Clone)]
pub struct SpawnSpec {
    /// Program to execute, passed to `execve` directly. It is never wrapped in `sh -c` by this function.
    pub program: String,
    /// Arguments after the program name.
    pub args: Vec<String>,
    /// Working directory of the child. The caller is responsible for checking it (see the `cwd` module).
    pub cwd: PathBuf,
    /// Complete environment of the child.
    pub env: Vec<(String, String)>,
    /// Initial size of the terminal.
    pub size: TermSize,
}

impl std::fmt::Debug for SpawnSpec {
    /// Prints environment variable names only, so values (which may hold secrets) never reach logs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let env_keys: Vec<&str> = self.env.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("SpawnSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("env_keys", &env_keys)
            .field("size", &self.size)
            .finish()
    }
}

/// A running child attached to a PTY. Dropping it kills the child's whole process group.
pub struct PtyChild {
    pty: pty_process::Pty,
    child: tokio::process::Child,
    pid: u32,
    group: Pid,
}

impl std::fmt::Debug for PtyChild {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyChild").field("pid", &self.pid).finish_non_exhaustive()
    }
}

/// Spawns `spec.program` on a new PTY as a session leader.
///
/// # Errors
/// Returns [`TermError::Spawn`] when the PTY cannot be opened, resized or the program cannot be started
/// (for example, when it does not exist).
pub fn spawn_pty(spec: &SpawnSpec) -> Result<PtyChild, TermError> {
    let (pty, pts) = pty_process::open().map_err(|e| TermError::Spawn(e.to_string()))?;
    pty.resize(pty_size(spec.size)).map_err(|e| TermError::Spawn(e.to_string()))?;
    let child = pty_process::Command::new(&spec.program)
        .args(&spec.args)
        .env_clear()
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&spec.cwd)
        .spawn(pts)
        .map_err(|e| TermError::Spawn(e.to_string()))?;
    let pid = child.id().ok_or_else(|| TermError::Spawn("child has no pid".to_string()))?;
    let group = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| TermError::Spawn("child pid is not a valid process id".to_string()))?;
    Ok(PtyChild { pty, child, pid, group })
}

impl PtyChild {
    /// Reads output from the terminal into `buf`. Returns 0 at end of file, which is when every process
    /// holding the terminal has closed it.
    ///
    /// # Errors
    /// Returns [`TermError::Io`] for I/O errors other than end of file.
    pub async fn read(&mut self, buf: &mut [u8]) -> Result<usize, TermError> {
        match self.pty.read(buf).await {
            Ok(n) => Ok(n),
            // Linux reports EIO on the master once the last slave descriptor is closed: that is end of output.
            Err(e) if e.raw_os_error() == Some(Errno::IO.raw_os_error()) => Ok(0),
            Err(e) => Err(TermError::Io(e)),
        }
    }

    /// Writes all of `data` to the terminal input and flushes it.
    ///
    /// # Errors
    /// Returns [`TermError::Io`] when the write fails.
    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), TermError> {
        self.pty.write_all(data).await?;
        self.pty.flush().await?;
        Ok(())
    }

    /// Changes the terminal size; the kernel delivers `SIGWINCH` to the foreground process group.
    ///
    /// # Errors
    /// Returns [`TermError::Io`] when the size cannot be set.
    pub fn resize(&mut self, size: TermSize) -> Result<(), TermError> {
        self.pty.resize(pty_size(size)).map_err(|e| TermError::Io(to_io(e)))
    }

    /// Sends `sig` to the child's whole process group. Returns `Ok` when the group no longer exists.
    ///
    /// # Errors
    /// Returns [`TermError::Io`] for errors other than "no such process group".
    pub fn signal_group(&self, sig: Signal) -> Result<(), TermError> {
        match rustix::process::kill_process_group(self.group, sig) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(TermError::Io(e.into())),
        }
    }

    /// Returns the exit code of the child, or its terminating signal number plus 128, once it has exited.
    /// Returns `None` while it is still running. This reaps the child when it has exited.
    pub fn try_wait(&mut self) -> Option<i32> {
        let status = match self.child.try_wait() {
            Ok(Some(status)) => status,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(pid = self.pid, error = %e, "try_wait on terminal child failed");
                return None;
            }
        };
        status.code().or_else(|| status.signal().map(|s| s + 128))
    }

    /// Process id of the child, which is also its process group id.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }
}

impl Drop for PtyChild {
    /// Kills the process group so no background job outlives its terminal. A group that is already gone
    /// is not an error.
    fn drop(&mut self) {
        if let Err(e) = self.signal_group(Signal::KILL) {
            tracing::debug!(pid = self.pid, error = %e, "kill of terminal process group on drop failed");
        }
    }
}

fn pty_size(size: TermSize) -> pty_process::Size {
    pty_process::Size::new(size.rows, size.cols)
}

fn to_io(e: pty_process::Error) -> io::Error {
    match e {
        pty_process::Error::Io(e) => e,
        pty_process::Error::Rustix(e) => e.into(),
        other => io::Error::other(other.to_string()),
    }
}
