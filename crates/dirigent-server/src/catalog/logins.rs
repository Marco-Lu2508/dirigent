//! Terminal sign-ins: starts the login runner for an option, forwards its events as catalog events and keeps the
//! handles for input, cancel and status. Typed text is never logged or stored.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dirigent_catalog::{LoginCommand, LoginError, LoginHandle, LoginLimits, LoginRunner};
use dirigent_protocol::api::{ErrorCode, LoginStartRequest, LoginStatus};
use dirigent_types::{AgentId, CatalogEvent, LoginEvent, LoginKind};
use tokio::sync::mpsc;

use super::events::publish;
use super::service::CatalogService;
use crate::error::HttpError;

/// Finished sign-ins kept before the oldest are dropped.
const KEEP: usize = 16;

/// Sign-ins kept for `logins/status` and `logins/input`.
#[derive(Default)]
pub struct Logins {
    map: Mutex<HashMap<String, LoginHandle>>,
}

impl Logins {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, LoginHandle>> {
        self.map.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, id: &str) -> Result<LoginHandle, HttpError> {
        self.lock().get(id).cloned().ok_or_else(|| HttpError::new(ErrorCode::NotFound, "sign-in not found"))
    }
}

impl CatalogService {
    /// Starts the terminal sign-in `request.option_id` of an agent and returns its id. Its events arrive as
    /// `CatalogEvent::Login`; when it succeeds the agent is probed again and its snapshot published.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent, `BadRequest` for an option that is not a terminal flow or needs a full
    /// terminal, `AgentUnavailable` when the program cannot start.
    pub async fn login_start(self: &Arc<Self>, request: LoginStartRequest) -> Result<String, HttpError> {
        let entry = self.entry(&request.agent_id)?;
        let options = if entry.status.login.is_empty() {
            dirigent_catalog::preflight::login_options(&entry.spec, &[])
        } else {
            entry.status.login.clone()
        };
        let bad = |why: &str| HttpError::new(ErrorCode::BadRequest, why);
        let option = options
            .iter()
            .find(|o| o.id == request.option_id)
            .ok_or_else(|| bad("unknown sign-in option"))?;
        if option.tui {
            return Err(bad("this sign-in needs the terminal"));
        }
        if !matches!(option.kind, LoginKind::Terminal | LoginKind::AcpTerminal) {
            return Err(bad("this option does not run in a terminal"));
        }
        let flow = entry
            .spec
            .auth
            .terminal
            .iter()
            .find(|f| f.id == option.id)
            .ok_or_else(|| bad("the catalog has no command for this sign-in"))?;
        let (_, launch) = self.launch_for(&request.agent_id)?;
        let mut args = if flow.replace_launch_args { Vec::new() } else { launch.command.args.clone() };
        args.extend(flow.args.iter().cloned());
        let login_id = format!("login-{}", uuid::Uuid::now_v7());
        let command = LoginCommand {
            login_id: login_id.clone(),
            program: launch.command.program.clone().into(),
            args,
            env: launch.command.env.clone(),
            cwd: std::env::temp_dir(),
        };
        let (events, received) = mpsc::channel(64);
        let handle = LoginRunner::new(LoginLimits::default())
            .start(command, events)
            .await
            .map_err(|err| HttpError::new(ErrorCode::AgentUnavailable, err.to_string()))?;
        {
            let mut map = self.logins.lock();
            if map.len() >= KEEP {
                map.retain(|_, h| h.status().running);
            }
            map.insert(login_id.clone(), handle);
        }
        let service = Arc::clone(self);
        let agent = request.agent_id;
        tokio::spawn(async move { service.forward_login(agent, received).await });
        Ok(login_id)
    }

    /// Publishes the sign-in's events; after a successful end, probes the agent again.
    async fn forward_login(self: Arc<Self>, agent: AgentId, mut received: mpsc::Receiver<LoginEvent>) {
        let mut ok = false;
        while let Some(event) = received.recv().await {
            if let LoginEvent::Finished { ok: finished_ok, .. } = &event {
                ok = *finished_ok;
            }
            publish(&self.hub, CatalogEvent::Login(event));
        }
        if ok && let Err(err) = self.auth_info(&agent).await {
            tracing::warn!(agent = %agent, error = %err.0.message, "could not check the sign-in after it finished");
        }
    }

    /// Types one line into a running sign-in. The text is never logged.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown sign-in, `Conflict` once it has ended, `BadRequest` for a refused line.
    pub async fn login_input(&self, login_id: &str, text: &str) -> Result<(), HttpError> {
        let handle = self.logins.get(login_id)?;
        handle.send_line(text).await.map_err(|err| match err {
            LoginError::NotRunning => HttpError::new(ErrorCode::Conflict, "the sign-in is not running"),
            LoginError::Refused(reason) => HttpError::new(ErrorCode::BadRequest, reason),
            other => HttpError::new(ErrorCode::AgentUnavailable, other.to_string()),
        })
    }

    /// Cancels a sign-in; cancelling one that has ended is not an error.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown sign-in.
    pub async fn login_cancel(&self, login_id: &str) -> Result<(), HttpError> {
        self.logins.get(login_id)?.cancel().await;
        Ok(())
    }

    /// The state and the end of the output of a sign-in.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown sign-in.
    pub fn login_status(&self, login_id: &str) -> Result<LoginStatus, HttpError> {
        let status = self.logins.get(login_id)?.status();
        Ok(LoginStatus { running: status.running, ok: status.ok, output: status.output })
    }
}
