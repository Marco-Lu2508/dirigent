//! Health-checked apply and rollback (plan P5 decision D11 and D12).
//!
//! After the atomic rename, the health check must pass within the deadline (60 s in production). If it does not, the
//! previous binary is copied back over the new one through a temporary file and renamed into place.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::UpdateError;
use crate::apply::{install, previous_path};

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
