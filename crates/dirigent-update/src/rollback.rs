//! Health-checked apply and rollback (plan P5 decision D11 and D12).
//!
//! After the atomic rename, the health check must pass within the deadline (60 s in production). If it does not, the
//! previous binary is copied back over the new one through a temporary file and renamed into place.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::UpdateError;
use crate::apply::{install, previous_path};

/// Monotonic counter keeping simultaneous in-process health-check copies apart.
static HEALTH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Deadline for the health check after an apply (D11).
pub const HEALTH_DEADLINE: Duration = Duration::from_secs(60);

/// Pause between health probes.
const PROBE_INTERVAL: Duration = Duration::from_millis(200);

/// Outcome of an apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyStatus {
    /// The new binary is installed and passed its health check.
    Applied,
    /// The health check failed; the previous binary is back in place. The server logs `reason` to PLAT-09.
    RolledBack {
        /// Why the new binary was rolled back.
        reason: String,
    },
}

/// Installs `staged` over `current`, then runs `health` until it passes or `deadline` elapses. A failing health check
/// restores the previous binary. `health` is a closure so the server can probe the new binary's self-check.
pub fn apply_binary(
    current: &Path,
    staged: &Path,
    health: &mut dyn FnMut() -> bool,
    deadline: Duration,
) -> Result<ApplyStatus, UpdateError> {
    install(current, staged)?;
    let started = Instant::now();
    loop {
        if health() {
            return Ok(ApplyStatus::Applied);
        }
        let elapsed = started.elapsed();
        if elapsed >= deadline {
            break;
        }
        std::thread::sleep(PROBE_INTERVAL.min(deadline.saturating_sub(elapsed)));
    }
    restore_previous(current)?;
    Ok(ApplyStatus::RolledBack {
        reason: format!("health check did not pass within {} s", deadline.as_secs()),
    })
}

/// Copies the kept previous binary back over `current`. The copy goes through a temporary file, so `current` is
/// replaced by one atomic rename and the previous binary stays in place.
pub fn restore_previous(current: &Path) -> Result<(), UpdateError> {
    let previous = previous_path(current);
    if !previous.exists() {
        return Err(UpdateError::Io("no previous binary to restore".into()));
    }
    let mut tmp = current.as_os_str().to_owned();
    tmp.push(".restore");
    let tmp = std::path::PathBuf::from(tmp);
    fs::copy(&previous, &tmp)?;
    fs::rename(&tmp, current)?;
    Ok(())
}

/// The production health probe after an install: the new binary must start (`--version` succeeds) *and* the
/// database must open for real. `--version` alone never touches the store, so a binary that starts but cannot
/// read or migrate the data would pass it and strand the next restart; this probe copies the database (with its
/// WAL) to a scratch file and verifies the copy — integrity check, schema version this build can open, one read
/// query — then opens it through the store so the decode paths run too.
///
/// Boundary, honestly: the copy is opened by the *running* binary's store code. The new binary's own migrations
/// still run at the real restart; before they touch the live database the store writes a timestamped
/// pre-migration snapshot with a manifest, so a bad migration can be rolled back to the pre-update data (see
/// `dirigent-store`), and the server route takes a pre-update snapshot before installing anything.
#[must_use]
pub fn health_check(binary: &Path, database: &Path) -> bool {
    if !binary_starts(binary) {
        return false;
    }
    let Some(copy) = copy_database(database) else {
        return false;
    };
    let healthy = verify_copy(&copy);
    remove_copy(&copy);
    healthy
}

/// Runs `<binary> --version` and reports whether it exited successfully.
fn binary_starts(binary: &Path) -> bool {
    Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Copies `database` (plus its `-wal`, when present) to a unique scratch file and returns the copy path.
fn copy_database(database: &Path) -> Option<PathBuf> {
    if !database.is_file() {
        return None;
    }
    let stamp = HEALTH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let copy = std::env::temp_dir().join(format!("dirigent-health-{}-{stamp}.sqlite3", std::process::id()));
    fs::copy(database, &copy).ok()?;
    let wal = PathBuf::from(format!("{}-wal", database.display()));
    if wal.is_file() {
        let wal_copy = PathBuf::from(format!("{}-wal", copy.display()));
        if fs::copy(&wal, &wal_copy).is_err() {
            let _ = fs::remove_file(&copy);
            return None;
        }
    }
    Some(copy)
}

/// Verifies a database copy read-only (integrity, schema, one read query), then opens it through the store so
/// session/settings decoding runs against the copied data.
fn verify_copy(copy: &Path) -> bool {
    if dirigent_store::verify_database(copy).is_err() {
        return false;
    }
    match dirigent_store::Store::open(copy) {
        Ok(store) => store.list_sessions_tolerant().is_ok(),
        Err(_) => false,
    }
}

/// Removes a scratch copy with its `-wal`/`-shm` sidecars.
fn remove_copy(copy: &Path) {
    let _ = fs::remove_file(copy);
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(PathBuf::from(format!("{}{suffix}", copy.display())));
    }
}
