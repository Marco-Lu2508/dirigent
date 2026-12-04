//! An in-memory container engine for the server tests. `exec` runs the program on this machine, the way the plan's
//! fake docker runs what follows `--`; every call is logged so a test can assert on mounts and commands.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dirigent_acp::AgentLifecycle;
use dirigent_drivers::sandbox::{
    ContainerSpec, ContainerState, Endpoint, Engine, ExecSpec, ExecStream, Listed, SandboxConfig,
    SandboxError,
};
use futures::future::BoxFuture;
use tokio::process::{Child, Command};

#[derive(Default)]
struct State {
    containers: Vec<(Listed, ContainerSpec)>,
    created: Vec<ContainerSpec>,
    execs: Vec<(String, ExecSpec)>,
    fail_create: Option<String>,
    hide_files: bool,
}

/// The engine. Clones share one state.
#[derive(Default, Clone)]
pub struct FakeEngine {
    state: Arc<Mutex<State>>,
    spawned: Arc<AtomicUsize>,
}

impl FakeEngine {
    /// Makes every create fail with `stderr` as the engine's message.
    pub fn fail_create(&self, stderr: &str) {
        self.state.lock().unwrap().fail_create = Some(stderr.to_owned());
    }

    /// Makes the engine run commands in a container that does not see the host's files.
    pub fn hide_files(&self, hide: bool) {
        self.state.lock().unwrap().hide_files = hide;
    }

    /// Every container specification created so far.
    pub fn created(&self) -> Vec<ContainerSpec> {
        self.state.lock().unwrap().created.clone()
    }

    /// Every `exec`, with the container it ran in.
    pub fn execs(&self) -> Vec<(String, ExecSpec)> {
        self.state.lock().unwrap().execs.clone()
    }

    /// How many programs this engine started.
    pub fn spawned(&self) -> usize {
        self.spawned.load(Ordering::SeqCst)
    }

    /// The names of the containers that exist.
    pub fn names(&self) -> Vec<String> {
        self.state.lock().unwrap().containers.iter().map(|(l, _)| l.name.clone()).collect()
    }
}

/// The agent's process as its lifecycle.
struct ChildLifecycle(Child);

impl AgentLifecycle for ChildLifecycle {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async move {
            match self.0.wait().await {
                Ok(status) => format!("exec exited with {status}"),
                Err(err) => format!("exec failed: {err}"),
            }
        })
    }

    fn kill(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.0.kill().await;
        })
    }
}

impl Engine for FakeEngine {
    fn list(&self, instance: &str) -> BoxFuture<'_, Result<Vec<Listed>, SandboxError>> {
        let instance = instance.to_owned();
        Box::pin(async move {
            let state = self.state.lock().unwrap();
            Ok(state
                .containers
                .iter()
                .map(|(l, _)| l.clone())
                .filter(|l| l.name.contains(&instance))
                .collect())
        })
    }

    fn create(&self, spec: ContainerSpec) -> BoxFuture<'_, Result<(), SandboxError>> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            if let Some(stderr) = state.fail_create.clone() {
                return Err(SandboxError::Create { stderr });
            }
            let workspace = spec.labels.get("dirigent.workspace").cloned().unwrap_or_default();
            let listed = Listed { name: spec.name.clone(), workspace, state: ContainerState::Created };
            state.created.push(spec.clone());
            state.containers.push((listed, spec));
            Ok(())
        })
    }

    fn start(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            if let Some((l, _)) = state.containers.iter_mut().find(|(l, _)| l.name == name) {
                l.state = ContainerState::Running;
            }
            Ok(())
        })
    }

    fn stop(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            if let Some((l, _)) = state.containers.iter_mut().find(|(l, _)| l.name == name) {
                l.state = ContainerState::Exited;
            }
            Ok(())
        })
    }

    fn remove(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            self.state.lock().unwrap().containers.retain(|(l, _)| l.name != name);
            Ok(())
        })
    }

    fn exec(&self, name: &str, spec: ExecSpec) -> BoxFuture<'_, Result<ExecStream, SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let hide = {
                let mut state = self.state.lock().unwrap();
                state.execs.push((name, spec.clone()));
                state.hide_files
            };
            // A container that does not see the host's files finds nothing to read.
            let program =
                if hide && spec.program == "cat" { "true".to_owned() } else { spec.program.clone() };
            let mut command = Command::new(program);
            command
                .args(&spec.args)
                .envs(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                .current_dir(&spec.cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let mut child = command.spawn().map_err(|e| SandboxError::Engine(format!("exec failed: {e}")))?;
            self.spawned.fetch_add(1, Ordering::SeqCst);
            let writer = child.stdin.take().unwrap();
            let reader = child.stdout.take().unwrap();
            let stderr = child.stderr.take().unwrap();
            Ok(ExecStream {
                reader: Box::pin(reader),
                writer: Box::pin(writer),
                stderr: Some(Box::pin(stderr)),
                lifecycle: Box::new(ChildLifecycle(child)),
            })
        })
    }
}

/// The engine factory the server is given: every manager runs over this engine, whatever the endpoint.
pub struct FakeEngines(pub FakeEngine);

impl dirigent_server::catalog::EngineFactory for FakeEngines {
    fn manager(
        &self,
        config: SandboxConfig,
        _endpoint: &Endpoint,
        instance: &str,
        data_dir: &std::path::Path,
    ) -> Result<Arc<dyn dirigent_server::catalog::SandboxRuntime>, SandboxError> {
        dirigent_server::catalog::sandbox::manager_over(self.0.clone(), config, instance, data_dir)
    }
}
