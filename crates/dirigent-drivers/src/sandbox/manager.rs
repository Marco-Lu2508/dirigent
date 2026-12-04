//! The sandbox manager: one container per workspace, reaped when idle and swept when orphaned.

mod exec;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use super::SandboxError;
use super::config::{Mounts, SandboxConfig, build_spec};
use super::engine::{Clock, ContainerState, Engine, SystemClock};
use super::validate::validate_mount;

pub use exec::ContainerInfo;

/// Bookkeeping for one workspace's container.
#[derive(Debug)]
struct Entry {
    /// Container name.
    name: String,
    /// Last time a turn started or the container was ensured.
    last_used: std::time::Instant,
    /// Turns currently running in the container.
    busy: usize,
}

/// One result of [`SandboxManager::check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckItem {
    /// What was checked.
    pub name: String,
    /// Whether it passed.
    pub ok: bool,
    /// What the operator should do when it failed.
    pub fix: Option<String>,
}

/// A snapshot of the manager's containers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxStatus {
    /// Containers this manager knows about.
    pub containers: usize,
    /// Containers with at least one running turn.
    pub busy: usize,
}

/// Keeps one sandbox container per workspace, through an [`Engine`].
pub struct SandboxManager<E: Engine, C: Clock = SystemClock> {
    cfg: SandboxConfig,
    instance: String,
    data_dir: PathBuf,
    engine: E,
    clock: C,
    entries: Mutex<HashMap<PathBuf, Entry>>,
}

impl<E: Engine, C: Clock> SandboxManager<E, C> {
    /// A manager for one Dirigent instance. Fails when the settings ask for something the sandbox never allows.
    pub fn new(
        cfg: SandboxConfig,
        instance: impl Into<String>,
        data_dir: PathBuf,
        engine: E,
        clock: C,
    ) -> Result<Self, SandboxError> {
        if cfg.network != "bridge" {
            return Err(SandboxError::Config(format!("network mode `{}` is not allowed", cfg.network)));
        }
        Ok(Self {
            cfg,
            instance: instance.into(),
            data_dir,
            engine,
            clock,
            entries: Mutex::new(HashMap::new()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Entry>> {
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Ensures the workspace has a running container and returns its name.
    ///
    /// Validates the workspace and install roots first. Creates and starts a container when none exists; a
    /// container that exists but is not running is removed and recreated once.
    pub async fn ensure(&self, workspace: &Path, install_roots: &[PathBuf]) -> Result<String, SandboxError> {
        validate_mount(workspace, &self.data_dir)?;
        for root in install_roots {
            validate_mount(root, &self.data_dir)?;
        }
        let key = canonical(workspace)?;
        let name = container_name(&self.instance, &key);
        let mounts = Mounts { workspace: key.clone(), install_roots: install_roots.to_vec() };
        let existing = self.engine.list(&self.instance).await?.into_iter().find(|l| l.name == name);
        match existing {
            Some(l) if l.state == ContainerState::Running => {}
            Some(l) => {
                self.engine.remove(&l.name).await?;
                self.create_and_start(&name, &mounts).await?;
            }
            None => self.create_and_start(&name, &mounts).await?,
        }
        let now = self.clock.now();
        let mut map = self.lock();
        let entry = map.entry(key).or_insert_with(|| Entry { name: name.clone(), last_used: now, busy: 0 });
        entry.last_used = now;
        Ok(name)
    }

    async fn create_and_start(&self, name: &str, mounts: &Mounts) -> Result<(), SandboxError> {
        let spec = build_spec(&self.cfg, name, &self.instance, mounts)?;
        self.engine.create(spec).await?;
        self.engine.start(name).await
    }

    /// Marks a turn started (`true`) or finished (`false`) in the workspace's container. Busy containers are never
    /// reaped. Unknown workspaces are ignored.
    pub fn set_busy(&self, workspace: &Path, busy: bool) -> Result<(), SandboxError> {
        let key = canonical(workspace)?;
        let now = self.clock.now();
        if let Some(entry) = self.lock().get_mut(&key) {
            if busy {
                entry.busy += 1;
                entry.last_used = now;
            } else {
                entry.busy = entry.busy.saturating_sub(1);
                entry.last_used = now;
            }
        }
        Ok(())
    }

    /// Stops and removes containers that have been idle for `idle_minutes` and have no running turn. Returns the
    /// names removed.
    pub async fn reap_idle(&self) -> Result<Vec<String>, SandboxError> {
        let idle = Duration::from_secs(self.cfg.idle_minutes.saturating_mul(60));
        let now = self.clock.now();
        let candidates: Vec<(PathBuf, String)> = self
            .lock()
            .iter()
            .filter(|(_, e)| e.busy == 0 && now.saturating_duration_since(e.last_used) >= idle)
            .map(|(k, e)| (k.clone(), e.name.clone()))
            .collect();
        let mut reaped = Vec::new();
        for (key, name) in candidates {
            // Re-check under the lock: a turn may have started since the snapshot.
            let still_idle = self
                .lock()
                .get(&key)
                .is_some_and(|e| e.busy == 0 && now.saturating_duration_since(e.last_used) >= idle);
            if !still_idle {
                continue;
            }
            self.engine.stop(&name).await?;
            self.engine.remove(&name).await?;
            self.lock().remove(&key);
            reaped.push(name);
        }
        Ok(reaped)
    }

    /// Stops and removes containers of this instance whose workspace is not in `live`. Containers of other
    /// instances are never touched. Returns the names removed.
    pub async fn sweep_orphans(&self, live: &HashSet<PathBuf>) -> Result<Vec<String>, SandboxError> {
        let mut removed = Vec::new();
        for l in self.engine.list(&self.instance).await? {
            if live.contains(Path::new(&l.workspace)) {
                continue;
            }
            if l.state == ContainerState::Running {
                self.engine.stop(&l.name).await?;
            }
            self.engine.remove(&l.name).await?;
            removed.push(l.name);
        }
        Ok(removed)
    }

    /// Checks that `probe_dir` may be mounted: the same mount rules `ensure` applies. The visibility probe
    /// (a file written on the host seen inside the container) needs the exec stream of CAT-10b and is not here.
    pub fn check(&self, probe_dir: &Path) -> Vec<CheckItem> {
        let item = match validate_mount(probe_dir, &self.data_dir) {
            Ok(()) => CheckItem { name: "workspace mount".to_owned(), ok: true, fix: None },
            Err(e) => CheckItem {
                name: "workspace mount".to_owned(),
                ok: false,
                fix: Some(format!("choose a workspace outside the refused paths: {e}")),
            },
        };
        vec![item]
    }

    /// A snapshot of the containers this manager knows about.
    pub fn status(&self) -> SandboxStatus {
        let map = self.lock();
        SandboxStatus { containers: map.len(), busy: map.values().filter(|e| e.busy > 0).count() }
    }
}

fn canonical(path: &Path) -> Result<PathBuf, SandboxError> {
    fs::canonicalize(path)
        .map_err(|e| SandboxError::Mount(format!("{} cannot be resolved: {e}", path.display())))
}

/// A stable container name: the instance id (restricted to name-safe characters) and a 64-bit FNV-1a hash of the
/// workspace path, so one workspace always maps to one name.
fn container_name(instance: &str, workspace: &Path) -> String {
    let safe: String = instance.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(24).collect();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in workspace.as_os_str().as_encoded_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("dirigent-{safe}-{hash:016x}")
}
