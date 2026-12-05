//! Signing in through ACP `authenticate` and signing out with `logout`, on one open agent connection.

use std::path::PathBuf;
use std::time::Duration;

use agent_client_protocol::Agent;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{AuthenticateRequest, LogoutRequest};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::config::AgentCommand;
use crate::error::AcpError;
use crate::probe::{Link, ProbeReport};

/// How long [`AcpAuth::connect`] waits for the handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// A request for the open connection.
pub(crate) enum Op {
    /// `authenticate` with a method id.
    Authenticate(String, oneshot::Sender<Result<(), AcpError>>),
    /// `logout`.
    Logout(oneshot::Sender<Result<(), AcpError>>),
}

/// An agent process kept open to sign in or out. Dropping it kills the agent.
pub struct AcpAuth {
    link: Link,
}

impl AcpAuth {
    /// Spawns the agent in `cwd` and runs the same handshake as a probe, with `session/new`, so the report tells
    /// whether a sign-in is needed (`auth_required`) and which methods exist. The connection stays open.
    ///
    /// # Errors
    /// [`AcpError::Spawn`] or [`AcpError::Initialize`] as for [`crate::AcpProbe::run`].
    pub async fn connect(command: AgentCommand, cwd: PathBuf) -> Result<(AcpAuth, ProbeReport), AcpError> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let (link, report) = Link::open(&command, &cwd, true, true, deadline, false).await?;
        Ok((AcpAuth { link }, report))
    }

    /// Signs in with the method `method_id` of the report (a method that is not a terminal one).
    ///
    /// # Errors
    /// [`AcpError::Protocol`] if the agent refuses (an unknown method, for example), [`AcpError::Closed`] if the
    /// agent is gone.
    pub async fn authenticate(&self, method_id: &str) -> Result<(), AcpError> {
        self.call(|reply| Op::Authenticate(method_id.to_owned(), reply)).await
    }

    /// Signs out. Only agents that report `can_logout` accept it.
    ///
    /// # Errors
    /// [`AcpError::Protocol`] if the agent refuses, [`AcpError::Closed`] if the agent is gone.
    pub async fn logout(&self) -> Result<(), AcpError> {
        self.call(Op::Logout).await
    }

    /// Kills the agent and waits until it is gone.
    pub async fn close(mut self) {
        self.link.finish().await;
    }

    async fn call(
        &self,
        op: impl FnOnce(oneshot::Sender<Result<(), AcpError>>) -> Op,
    ) -> Result<(), AcpError> {
        let (reply, answer) = oneshot::channel();
        self.link.ops.send(op(reply)).map_err(|_| AcpError::Closed)?;
        answer.await.unwrap_or(Err(AcpError::Closed))
    }
}

/// Answers requests until the [`AcpAuth`] is closed.
pub(crate) async fn serve_ops(cx: &ConnectionTo<Agent>, mut ops: mpsc::UnboundedReceiver<Op>) {
    while let Some(op) = ops.recv().await {
        let (reply, result) = match op {
            Op::Authenticate(id, reply) => {
                (reply, cx.send_request(AuthenticateRequest::new(id)).block_task().await.map(|_| ()))
            }
            Op::Logout(reply) => {
                (reply, cx.send_request(LogoutRequest::new()).block_task().await.map(|_| ()))
            }
        };
        let _ = reply.send(result.map_err(|error| AcpError::Protocol(error.to_string())));
    }
}
