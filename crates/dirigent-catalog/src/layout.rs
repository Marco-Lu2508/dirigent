//! The on-disk layout of installs under the data directory, the atomic `active.json`, and the per-agent lock.
//!
//! ```text
//! agents/<id>/<version>/<platform>/   one immutable install per version, with `.dirigent-install.json`
//! agents/<id>/active.json             {"version","platform"}, replaced by temp file and rename
//! agents/<id>/home/                   HOME of script installs and sandboxed runs
//! agents/<id>/.lock                   `flock` against a second server process
//! agents/<id>/.staging-*              half-finished installs, swept at start
//! ```

use std::fs::File;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use dirigent_types::ids::AgentId;
use serde::{Deserialize, Serialize};

use crate::install_error::InstallError;

/// Name of the record file inside every install directory.
pub const RECORD_FILE: &str = ".dirigent-install.json";
/// Prefix of directories that hold an install in progress.
pub const STAGING_PREFIX: &str = ".staging-";

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Paths below the data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The data directory.
    pub data_dir: PathBuf,
}

impl Layout {
    /// A layout rooted at `data_dir`.
    #[must_use]
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// `agents/`.
    #[must_use]
    pub fn agents_dir(&self) -> PathBuf {
        self.data_dir.join("agents")
    }

    /// `agents/<id>/`.
    #[must_use]
    pub fn agent_dir(&self, id: &AgentId) -> PathBuf {
        self.agents_dir().join(id.as_str())
    }

    /// `agents/<id>/<version>/<platform>/`.
    #[must_use]
    pub fn install_dir(&self, id: &AgentId, version: &str, platform: &str) -> PathBuf {
        self.agent_dir(id).join(version).join(platform)
    }

    /// `agents/<id>/active.json`.
    #[must_use]
    pub fn active_file(&self, id: &AgentId) -> PathBuf {
        self.agent_dir(id).join("active.json")
    }

    /// `agents/<id>/home/`.
    #[must_use]
    pub fn home(&self, id: &AgentId) -> PathBuf {
        self.agent_dir(id).join("home")
    }

    /// `agents/<id>/.lock`.
    #[must_use]
    pub fn lock_file(&self, id: &AgentId) -> PathBuf {
        self.agent_dir(id).join(".lock")
    }

    /// `cache/downloads/`: archives named by their sha256.
    #[must_use]
    pub fn downloads_dir(&self) -> PathBuf {
        self.data_dir.join("cache").join("downloads")
    }

    /// `cache/npm/`.
    #[must_use]
    pub fn npm_cache(&self) -> PathBuf {
        self.data_dir.join("cache").join("npm")
    }

    /// `cache/uv/`.
    #[must_use]
    pub fn uv_cache(&self) -> PathBuf {
        self.data_dir.join("cache").join("uv")
    }

    /// A fresh staging directory name below the agent's directory. The directory is not created.
    #[must_use]
    pub fn staging_dir(&self, id: &AgentId) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        self.agent_dir(id).join(format!("{STAGING_PREFIX}{}-{n}", std::process::id()))
    }
}

/// True when `text` is one ordinary path component: no separator, no `..`, not empty.
#[must_use]
pub fn is_plain(text: &str) -> bool {
    let mut parts = Path::new(text).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) && !text.starts_with('.')
}

/// What `active.json` holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Active {
    /// The active version.
    pub version: String,
    /// The platform key of its install directory.
    pub platform: String,
}

/// Reads `active.json`. A missing or unreadable file is `None`.
#[must_use]
pub fn read_active(layout: &Layout, id: &AgentId) -> Option<Active> {
    let text = std::fs::read_to_string(layout.active_file(id)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Replaces `active.json` atomically: the content goes to a temp file in the same directory, then renames over it.
///
/// # Errors
///
/// Returns [`InstallError::Io`] when the file cannot be written or renamed.
pub fn write_active(layout: &Layout, id: &AgentId, active: &Active) -> Result<(), InstallError> {
    let target = layout.active_file(id);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = target.with_file_name(format!("active.json.tmp-{}-{n}", std::process::id()));
    let text = serde_json::to_string(active).map_err(|e| std::io::Error::other(e.to_string()))?;
    let result = (|| {
        let mut file = File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    Ok(result?)
}

/// Holds `agents/<id>/.lock` until dropped. A second holder, in this or another process, gets `Busy`.
#[derive(Debug)]
pub struct AgentLock {
    file: File,
}

impl Drop for AgentLock {
    /// Releases the lock explicitly. Closing the file is not enough: a `flock` lasts until the last copy of its file
    /// descriptor is closed, and a process that another thread forks holds a copy from `fork` until `exec`. Without
    /// the explicit unlock, a lock that was just dropped can look taken for that long and the next caller gets `Busy`.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

impl AgentLock {
    /// Takes the lock without waiting.
    ///
    /// # Errors
    ///
    /// Returns [`InstallError::Busy`] when another holder has it, [`InstallError::Io`] for other failures.
    pub fn acquire(layout: &Layout, id: &AgentId) -> Result<Self, InstallError> {
        std::fs::create_dir_all(layout.agent_dir(id))?;
        let file = File::options().create(true).truncate(false).write(true).open(layout.lock_file(id))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(InstallError::Busy),
            Err(std::fs::TryLockError::Error(e)) => Err(InstallError::Io(e)),
        }
    }
}

/// Removes its directory when dropped, unless disarmed. Covers errors and a cancelled (dropped) install future.
#[derive(Debug)]
pub struct DirGuard {
    path: Option<PathBuf>,
    prune_parent: bool,
}

impl DirGuard {
    /// Guards `path`; nothing exists yet and nothing is created.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path: Some(path), prune_parent: false }
    }

    /// Also removes the parent directory when it ends up empty (the version directory above a platform directory).
    #[must_use]
    pub fn prune_parent(mut self) -> Self {
        self.prune_parent = true;
        self
    }

    /// Keeps the directory.
    pub fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for DirGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_dir_all(&path);
            if self.prune_parent
                && let Some(parent) = path.parent()
            {
                // Fails, and so keeps the directory, when another platform's install is still in it.
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    /// A copy of the lock's descriptor that outlives the guard (what a forked child holds until its `exec`) must not
    /// keep the lock taken, and a real second holder still gets `Busy`.
    #[test]
    fn dropping_the_guard_frees_the_lock_even_while_a_descriptor_copy_lives() {
        let dir = tempfile::tempdir().expect("temp dir");
        let layout = Layout::new(dir.path().to_path_buf());
        let id = AgentId::new("alpha");
        let guard = AgentLock::acquire(&layout, &id).expect("first holder");
        assert!(matches!(AgentLock::acquire(&layout, &id), Err(InstallError::Busy)));
        let forked_copy = guard.file.try_clone().expect("duplicate the descriptor");
        drop(guard);
        let again = AgentLock::acquire(&layout, &id).expect("free although a copy of its descriptor lives");
        drop(forked_copy);
        drop(again);
    }
}
