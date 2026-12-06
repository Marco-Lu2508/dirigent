//! Optional JSON-lines file sink for the log ring (P2 decision D11). Only redacted entries reach this file: the caller
//! passes entries that already went through the layer's redaction.
//!
//! The active file is `dirigent.log`, created with mode 0600. When a write would take it past the rotation size it is
//! renamed to `.1`, the older rotations move up, and the oldest kept file (`.3`) is dropped.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use dirigent_types::LogEntry;

/// Size at which the active file is rotated: 10 MiB (D11).
pub const DEFAULT_ROTATE_BYTES: u64 = 10 * 1024 * 1024;

/// Rotated files kept besides the active one: `.1`, `.2` and `.3` (D11).
pub const ROTATED_FILES: u32 = 3;

/// The open file and the bytes it holds. The file is opened on the first write, so a server that never logs creates
/// nothing.
#[derive(Debug, Default)]
struct Active {
    file: Option<File>,
    written: u64,
}

/// Appends redacted entries as JSON lines to a rotated file. `Send + Sync`.
#[derive(Debug)]
pub struct FileSink {
    path: PathBuf,
    rotate_bytes: u64,
    active: Mutex<Active>,
    reported: AtomicBool,
}

impl FileSink {
    /// A sink writing to `path`, rotated at [`DEFAULT_ROTATE_BYTES`]. The parent directory is created on the first write.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self::with_limit(path, DEFAULT_ROTATE_BYTES)
    }

    /// A sink writing to `path`, rotated once the active file would exceed `rotate_bytes`.
    #[must_use]
    pub fn with_limit(path: PathBuf, rotate_bytes: u64) -> Self {
        Self { path, rotate_bytes, active: Mutex::new(Active::default()), reported: AtomicBool::new(false) }
    }

    /// Writes one entry as a JSON line. Failures never reach the caller: the first one is logged once with its I/O kind
    /// and no path, and later failures are dropped silently.
    pub fn write(&self, entry: &LogEntry) {
        if let Err(err) = self.append(entry) {
            // The lock is released before logging, so the error event may re-enter the layer without deadlock.
            if !self.reported.swap(true, Ordering::Relaxed) {
                tracing::error!(kind = ?err.kind(), "could not write the log file");
            }
        }
    }

    /// Deletes the active file and every rotated file. The next write creates a new active file.
    ///
    /// # Errors
    ///
    /// Fails with the I/O error of the first file that exists and cannot be removed.
    pub fn clear(&self) -> io::Result<()> {
        let mut active = self.lock();
        active.file = None;
        active.written = 0;
        for path in std::iter::once(self.path.clone()).chain((1..=ROTATED_FILES).map(|n| self.rotated(n))) {
            remove_if_present(&path)?;
        }
        Ok(())
    }

    fn append(&self, entry: &LogEntry) -> io::Result<()> {
        let mut line =
            serde_json::to_string(entry).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        line.push('\n');
        let len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        let mut active = self.lock();
        if active.file.is_none() {
            active.written = self.open(&mut active)?;
        }
        if active.written > 0 && active.written.saturating_add(len) > self.rotate_bytes {
            self.rotate(&mut active)?;
            active.written = self.open(&mut active)?;
        }
        let Some(file) = active.file.as_mut() else {
            // INVARIANT: `open` above stored the file or returned an error.
            return Err(io::Error::other("log file is not open"));
        };
        file.write_all(line.as_bytes())?;
        active.written = active.written.saturating_add(len);
        Ok(())
    }

    /// Opens the active file for appending, creating it with mode 0600, and returns its current size.
    fn open(&self, active: &mut Active) -> io::Result<u64> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).mode(0o600).open(&self.path)?;
        let size = file.metadata()?.len();
        active.file = Some(file);
        Ok(size)
    }

    /// Shifts the rotated files up by one, drops the oldest and moves the active file to `.1`.
    fn rotate(&self, active: &mut Active) -> io::Result<()> {
        active.file = None;
        remove_if_present(&self.rotated(ROTATED_FILES))?;
        for n in (1..ROTATED_FILES).rev() {
            rename_if_present(&self.rotated(n), &self.rotated(n + 1))?;
        }
        rename_if_present(&self.path, &self.rotated(1))
    }

    fn rotated(&self, n: u32) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(format!(".{n}"));
        PathBuf::from(name)
    }

    fn lock(&self) -> MutexGuard<'_, Active> {
        // A panic inside the lock leaves at most a stale size counter; the sink keeps working.
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Removes `path`, treating a missing file as already removed.
fn remove_if_present(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Renames `from` to `to`, treating a missing source as nothing to move.
fn rename_if_present(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::rename(from, to) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
