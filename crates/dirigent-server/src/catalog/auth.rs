//! Signing in and out and reading an agent's controls without a session: level-3 probes of a launched agent.

use std::sync::Arc;
use std::time::Duration;

use dirigent_acp::{AcpAuth, AcpError, AcpSession, AcpSessionConfig, ProbeOptions, ProbeReport};
use dirigent_catalog::preflight::login_options;
use dirigent_protocol::api::ErrorCode;
use dirigent_types::{AgentId, AgentSpec, AuthInfo, AuthState, CatalogEvent, SessionControls};

use super::events::publish;
use super::service::CatalogService;
use crate::error::HttpError;
use crate::sessions::now_ms;

/// How long one probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

impl CatalogService {
    /// Starts the agent, asks for a session and reports its sign-in state. The catalog's snapshot of the agent is
    /// refreshed and published.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent, `AgentUnavailable` when it cannot start.
    pub async fn auth_info(self: &Arc<Self>, id: &AgentId) -> Result<AuthInfo, HttpError> {
        let report = self.probe_session(id).await?;
        self.record(id, &report)
    }

    /// Signs in with an announced method that `authenticate` handles.
    ///
    /// # Errors
    ///
    /// `BadRequest` for a method the agent did not announce or one that needs the terminal, `AgentUnavailable`
    /// when the agent cannot start or refuses.
    pub async fn authenticate(
        self: &Arc<Self>,
        id: &AgentId,
        method_id: &str,
    ) -> Result<AuthInfo, HttpError> {
        let (auth, report) = self.connect(id).await?;
        let method = report.auth_methods.iter().find(|m| m.id == method_id).cloned();
        let outcome = match method {
            None => Err(HttpError::new(ErrorCode::BadRequest, "the agent announced no such sign-in method")),
            Some(m) if m.terminal => {
                Err(HttpError::new(ErrorCode::BadRequest, "this sign-in method needs the terminal"))
            }
            Some(_) => auth.authenticate(method_id).await.map_err(|err| {
                HttpError::new(ErrorCode::AgentUnavailable, format!("the agent refused the sign-in: {err}"))
            }),
        };
        auth.close().await;
        outcome?;
        self.auth_info(id).await
    }

    /// Signs out.
    ///
    /// # Errors
    ///
    /// `Unsupported` when the agent cannot sign out, `AgentUnavailable` when it cannot start or refuses.
    pub async fn logout(self: &Arc<Self>, id: &AgentId) -> Result<AuthInfo, HttpError> {
        let (auth, report) = self.connect(id).await?;
        let outcome = if report.can_logout {
            auth.logout().await.map_err(|err| {
                HttpError::new(ErrorCode::AgentUnavailable, format!("the agent refused to sign out: {err}"))
            })
        } else {
            Err(HttpError::new(ErrorCode::Unsupported, "this agent does not support signing out"))
        };
        auth.close().await;
        outcome?;
        self.auth_info(id).await
    }

    /// The controls an agent offers before any session exists, from a short session that is closed again.
    ///
    /// # Errors
    ///
    /// `AgentAuthRequired` when the agent needs a sign-in first, `AgentUnavailable` when it cannot start.
    pub async fn controls_of(self: &Arc<Self>, id: &AgentId) -> Result<SessionControls, HttpError> {
        let (info, launch) = self.launch_for(id)?;
        let config =
            AcpSessionConfig::new(launch.command, std::env::temp_dir()).with_handshake_timeout(PROBE_TIMEOUT);
        match AcpSession::start(config).await {
            Ok((session, _events)) => {
                let controls = session.controls().unwrap_or_default();
                session.shutdown().await;
                Ok(controls)
            }
            Err(AcpError::AuthRequired(_)) => Err(HttpError::new(
                ErrorCode::AgentAuthRequired,
                format!("the agent {} ({id}) needs a sign-in first", info.name),
            )),
            Err(err) => Err(HttpError::new(ErrorCode::AgentUnavailable, err.to_string())),
        }
    }

    async fn probe_session(self: &Arc<Self>, id: &AgentId) -> Result<ProbeReport, HttpError> {
        let (_, launch) = self.launch_for(id)?;
        let options = ProbeOptions { timeout: PROBE_TIMEOUT, new_session: true };
        self.probe
            .probe(launch.command, std::env::temp_dir(), options)
            .await
            .map_err(|err| HttpError::new(ErrorCode::AgentUnavailable, err.to_string()))
    }

    async fn connect(self: &Arc<Self>, id: &AgentId) -> Result<(AcpAuth, ProbeReport), HttpError> {
        let (_, launch) = self.launch_for(id)?;
        AcpAuth::connect(launch.command, std::env::temp_dir())
            .await
            .map_err(|err| HttpError::new(ErrorCode::AgentUnavailable, err.to_string()))
    }

    /// Stores what a probe found in the agent's status, publishes the entry and returns the sign-in view.
    pub(crate) fn record(&self, id: &AgentId, report: &ProbeReport) -> Result<AuthInfo, HttpError> {
        let mut entries = self.lock();
        let entry = entries
            .iter_mut()
            .find(|e| e.spec.id == *id)
            .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "agent not found"))?;
        let info = auth_info_of(&entry.spec, report);
        entry.status.auth = info.state;
        entry.status.login.clone_from(&info.login);
        entry.status.checked_at_ms = Some(now_ms());
        let view = entry.view();
        drop(entries);
        publish(&self.hub, CatalogEvent::Agent(Box::new(view)));
        Ok(info)
    }
}

/// The sign-in view of a probe: signed out, signed in (the agent announces methods and let the session start), or
/// no sign-in at all.
fn auth_info_of(spec: &AgentSpec, report: &ProbeReport) -> AuthInfo {
    let state = if report.auth_required {
        AuthState::Unauthenticated
    } else if report.auth_methods.is_empty() {
        AuthState::NotRequired
    } else {
        AuthState::Authenticated
    };
    let methods = report.auth_methods.clone();
    let login = login_options(spec, &methods);
    AuthInfo { state, methods, login, can_logout: report.can_logout }
}
