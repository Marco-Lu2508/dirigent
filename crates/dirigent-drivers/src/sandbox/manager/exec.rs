//! Running agents in the workspace's container, and listing and stopping containers.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use std::time::Duration;

use dirigent_acp::{AgentLifecycle, AttachedStream};
use futures::future::BoxFuture;
use tokio::io::AsyncReadExt;

use super::{SandboxManager, canonical};
use crate::sandbox::SandboxError;
use crate::sandbox::engine::{Clock, Engine, ExecSpec};

/// One container the manager keeps, for status pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerInfo {
    /// Container name.
    pub name: String,
    /// The workspace it serves.
    pub workspace: PathBuf,
    /// Agents running in it.
    pub busy: usize,
    /// Seconds since it was last used.
    pub idle_secs: u64,
}

/// Marks the container busy for as long as the agent runs, and free again when it ends or is dropped.
struct BusyLifecycle<E: Engine, C: Clock> {
    inner: Box<dyn AgentLifecycle>,
    manager: Arc<SandboxManager<E, C>>,
    workspace: PathBuf,
    released: bool,
}

impl<E: Engine, C: Clock> BusyLifecycle<E, C> {
    fn release(&mut self) {
        if !self.released {
            self.released = true;
            let _ = self.manager.set_busy(&self.workspace, false);
        }
    }
}

impl<E: Engine, C: Clock> AgentLifecycle for BusyLifecycle<E, C> {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        self.inner.exited()
    }

    fn kill(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.inner.kill().await;
            self.release();
        })
    }
}

impl<E: Engine, C: Clock> Drop for BusyLifecycle<E, C> {
    fn drop(&mut self) {
        self.release();
    }
}

impl<E: Engine, C: Clock> SandboxManager<E, C> {
    /// Runs `spec` in the container of `workspace` (created and started when needed) and returns the agent's
    /// streams, ready for `AcpSession::start_stream`. The container counts as busy until the agent ends.
    ///
    /// # Errors
    ///
    /// The errors of [`SandboxManager::ensure`], and the engine's when the command cannot start.
    pub async fn exec(
        self: &Arc<Self>,
        workspace: &Path,
        spec: ExecSpec,
    ) -> Result<AttachedStream, SandboxError> {
        let name = self.ensure(workspace, &self.cfg.install_roots).await?;
        let stream = self.engine.exec(&name, spec).await?;
        let key = canonical(workspace)?;
        self.set_busy(&key, true)?;
        let lifecycle = BusyLifecycle {
            inner: stream.lifecycle,
            manager: Arc::clone(self),
            workspace: key,
            released: false,
        };
        let mut attached = AttachedStream::new(stream.reader, stream.writer, lifecycle);
        if let Some(stderr) = stream.stderr {
            attached = attached.with_stderr(stderr);
        }
        Ok(attached)
    }

    /// Reads `file` as the container sees it (`cat`), to prove that the host's files are mounted. The answer is cut
    /// at 64 KiB and the command gets 20 seconds.
    ///
    /// # Errors
    ///
    /// The errors of [`SandboxManager::ensure`] and of the engine, [`SandboxError::Engine`] when the command does not
    /// answer in time.
    pub async fn read_file(&self, workspace: &Path, file: &Path) -> Result<String, SandboxError> {
        let name = self.ensure(workspace, &self.cfg.install_roots).await?;
        let spec = ExecSpec {
            cwd: workspace.to_path_buf(),
            program: "cat".to_owned(),
            args: vec![file.display().to_string()],
            env: Vec::new(),
        };
        let mut stream = self.engine.exec(&name, spec).await?;
        let mut out = Vec::new();
        let result = {
            let mut limited = (&mut stream.reader).take(64 * 1024);
            tokio::time::timeout(Duration::from_secs(20), limited.read_to_end(&mut out)).await
        };
        stream.lifecycle.kill().await;
        match result {
            Ok(Ok(_)) => Ok(String::from_utf8_lossy(&out).into_owned()),
            Ok(Err(err)) => Err(SandboxError::Engine(err.to_string())),
            Err(_) => Err(SandboxError::Engine("the check command did not answer in time".to_owned())),
        }
    }

    /// Stops and removes the container of `workspace`. Returns whether this manager knew one.
    ///
    /// # Errors
    ///
    /// The engine's error text.
    pub async fn stop_workspace(&self, workspace: &Path) -> Result<bool, SandboxError> {
        let key = canonical(workspace)?;
        let Some(name) = self.lock().get(&key).map(|entry| entry.name.clone()) else {
            return Ok(false);
        };
        self.engine.stop(&name).await?;
        self.engine.remove(&name).await?;
        self.lock().remove(&key);
        Ok(true)
    }

    /// The containers this manager knows about.
    pub fn containers(&self) -> Vec<ContainerInfo> {
        let now = self.clock.now();
        let mut rows: Vec<ContainerInfo> = self
            .lock()
            .iter()
            .map(|(workspace, entry)| ContainerInfo {
                name: entry.name.clone(),
                workspace: workspace.clone(),
                busy: entry.busy,
                idle_secs: now.saturating_duration_since(entry.last_used).as_secs(),
            })
            .collect();
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        rows
    }

    /// The settings this manager was built with.
    pub fn config(&self) -> &crate::sandbox::SandboxConfig {
        &self.cfg
    }
}
