//! How a command running through the Engine API is reported and ended (see [`ExecLifecycle`]).

use std::time::Duration;

use bollard::Docker;
use bollard::exec::{CreateExecOptions, StartExecOptions};
use dirigent_acp::AgentLifecycle;
use futures::future::BoxFuture;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::bollard_exec::{describe_exit, kill_command};

/// How often the exit status is asked while the engine has not recorded the end of the program yet.
const POLL: Duration = Duration::from_millis(50);
/// How many polls `exited` waits for the recorded exit status after the output ended (about 10 seconds).
const EXIT_POLLS: u32 = 200;
/// How long `kill` waits for the program to end after each signal.
const KILL_GRACE: Duration = Duration::from_secs(2);
/// Upper bound of the whole `kill`, whatever the engine does.
const KILL_LIMIT: Duration = Duration::from_secs(15);

/// The lifecycle of one exec. The Engine API has no call that kills an exec, and the `Pid` that `inspect_exec`
/// returns is a pid of the engine's host, not of the container, so it cannot be signalled from inside. `kill`
/// therefore runs a small helper exec in the container that signals every process whose environment holds this
/// exec's marker variable (the program and its children): TERM first, KILL when it is still running after a grace
/// period. Then it drops the output pipes. The program does not have to be wrapped in a shell for this.
pub(super) struct ExecLifecycle {
    docker: Docker,
    container: String,
    exec_id: String,
    marker: String,
    done: watch::Receiver<bool>,
    pump: JoinHandle<()>,
}

impl ExecLifecycle {
    /// `done` turns true when the pump has ended the output pipes; `pump` is its task.
    pub(super) fn new(
        docker: Docker,
        container: &str,
        exec_id: String,
        marker: String,
        done: watch::Receiver<bool>,
        pump: JoinHandle<()>,
    ) -> Self {
        Self { docker, container: container.to_owned(), exec_id, marker, done, pump }
    }

    async fn running(&self) -> bool {
        self.docker.inspect_exec(&self.exec_id).await.is_ok_and(|inspect| inspect.running == Some(true))
    }

    /// Runs the helper detached. A failure is not an error: the caller checks whether the program ended.
    async fn signal(&self, signal: &str) {
        let helper =
            CreateExecOptions { cmd: Some(kill_command(&self.marker, signal)), ..Default::default() };
        let Ok(created) = self.docker.create_exec(&self.container, helper).await else {
            return;
        };
        let options = StartExecOptions { detach: true, tty: false, output_capacity: None };
        let _ = self.docker.start_exec(&created.id, Some(options)).await;
    }

    /// Waits up to `grace` until the program is not running any more; whether it ended.
    async fn wait_ended(&self, grace: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + grace;
        while self.running().await {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(POLL).await;
        }
        true
    }

    async fn end(&self) {
        if !self.running().await {
            return;
        }
        self.signal("TERM").await;
        if self.wait_ended(KILL_GRACE).await {
            return;
        }
        self.signal("KILL").await;
        self.wait_ended(KILL_GRACE).await;
    }
}

impl AgentLifecycle for ExecLifecycle {
    /// Resolves after the output pipes ended and the engine recorded the exit status. Every await point only reads
    /// state (`wait_for` on a watch channel, an `inspect_exec` request), so dropping the future loses nothing.
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async move {
            let _ = self.done.wait_for(|ended| *ended).await;
            for _ in 0..EXIT_POLLS {
                match self.docker.inspect_exec(&self.exec_id).await {
                    Ok(inspect) => {
                        if let Some(reason) = describe_exit(&inspect) {
                            return reason;
                        }
                    }
                    Err(err) => return format!("exec failed: {err}"),
                }
                tokio::time::sleep(POLL).await;
            }
            "exec ended without an exit status from the engine".to_owned()
        })
    }

    fn kill(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = tokio::time::timeout(KILL_LIMIT, self.end()).await;
            self.pump.abort();
        })
    }
}

impl Drop for ExecLifecycle {
    fn drop(&mut self) {
        self.pump.abort();
    }
}
