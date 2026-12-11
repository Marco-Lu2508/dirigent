//! Changes to the catalog: adding, updating and removing agents, install jobs, pins and update checks.

use std::sync::Arc;

use dirigent_catalog::{InstallError, InstallOptions};
use dirigent_protocol::api::{
    ErrorCode, InstallRequest, PinRequest, UninstallRequest, UpdateAgentRequest, UpdateRow, UpdatesRequest,
    UpdatesResponse,
};
use dirigent_store::AgentDefRow;
use dirigent_types::{
    AgentId, AgentSource, AgentSpec, AgentStatus, CatalogEntry, CatalogEvent, JobKind, JobView,
    PreflightLevel,
};

use super::{CatalogService, Entry};
use crate::catalog::events::publish;
use crate::error::HttpError;
use crate::sessions::now_ms;

fn bad(message: impl Into<String>) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

fn unknown(id: &AgentId) -> HttpError {
    HttpError::new(ErrorCode::NotFound, format!("agent not found: {id}"))
}

/// Maps an installer failure to the status a client should see.
pub(crate) fn install_error(err: &InstallError) -> HttpError {
    match err {
        InstallError::NotInstalled(_) => HttpError::new(ErrorCode::NotFound, err.to_string()),
        InstallError::ActiveVersion(_) | InstallError::Busy => {
            HttpError::new(ErrorCode::Conflict, err.to_string())
        }
        _ => bad(err.to_string()),
    }
}

/// Whether `spec` takes an id or alias that an existing entry already has.
pub(crate) fn name_taken(entries: &[Entry], spec: &AgentSpec) -> bool {
    let mine = std::iter::once(spec.id.as_str()).chain(spec.aliases.iter().map(String::as_str));
    let mine: Vec<&str> = mine.collect();
    entries.iter().any(|e| {
        let theirs = std::iter::once(e.spec.id.as_str()).chain(e.spec.aliases.iter().map(String::as_str));
        theirs.into_iter().any(|name| mine.contains(&name))
    })
}

impl CatalogService {
    /// Adds an agent the user defined. The id and aliases must be unused by every built-in, file and stored entry.
    ///
    /// # Errors
    ///
    /// `BadRequest` for a source other than registry, distribution or command, an unsafe id, or a taken name.
    pub fn add_spec(
        self: &Arc<Self>,
        mut spec: AgentSpec,
        source: AgentSource,
    ) -> Result<CatalogEntry, HttpError> {
        if !matches!(source, AgentSource::Registry | AgentSource::Distribution | AgentSource::Command) {
            return Err(bad("only registry, distribution and command agents can be added"));
        }
        if !dirigent_catalog::layout::is_plain(spec.id.as_str()) {
            return Err(bad("the id must be one plain word of letters, digits, `-` and `_`"));
        }
        spec.source = source;
        let now = now_ms();
        let view = {
            let mut entries = self.lock();
            if name_taken(&entries, &spec) {
                return Err(bad(format!("the name {} is already taken by another agent", spec.id)));
            }
            let row = AgentDefRow {
                id: spec.id.clone(),
                source,
                spec: spec.clone(),
                created_at_ms: now,
                updated_at_ms: now,
            };
            self.store.put_agent_def(&row)?;
            let entry = Entry::new(spec, super::default_state(), true);
            let view = entry.view();
            entries.push(entry);
            view
        };
        publish(&self.hub, CatalogEvent::Agent(Box::new(view.clone())));
        self.spawn_refresh(&view.spec.id);
        Ok(view)
    }

    pub(crate) fn spawn_refresh(self: &Arc<Self>, id: &AgentId) {
        if tokio::runtime::Handle::try_current().is_ok() {
            let service = Arc::clone(self);
            let id = id.clone();
            tokio::spawn(async move { service.refresh(&id, PreflightLevel::Local).await });
        }
    }

    /// Changes an agent's overrides. Secret values go to the secrets store; the entry keeps only their names.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent, `BadRequest` for a bad secret name or a rename of a built-in.
    pub fn update(self: &Arc<Self>, req: UpdateAgentRequest) -> Result<CatalogEntry, HttpError> {
        let id = req.agent_id.clone();
        let (mut spec, mut state, editable) = self.snapshot(&id)?;
        if let Some(name) = req.name {
            if !editable {
                return Err(bad("built-in and file agents cannot be renamed"));
            }
            spec.name = name;
        }
        let secrets = req.secrets.unwrap_or_default();
        if let Some(name) = secrets.keys().find(|name| !valid_secret_name(name)) {
            return Err(bad(format!("secret name {name:?} must match [A-Z_][A-Z0-9_]*")));
        }
        for (name, value) in &secrets {
            self.secrets.put(&id, name, value).map_err(|err| {
                tracing::error!(agent = %id, error = %err, "could not store a secret");
                HttpError::internal()
            })?;
            if !state.secret_names.contains(name) {
                state.secret_names.push(name.clone());
            }
        }
        state.enabled = req.enabled.unwrap_or(state.enabled);
        state.args = req.args.or(state.args);
        state.env = req.env.unwrap_or(state.env);
        state.source_preference = req.source_preference.unwrap_or(state.source_preference);
        state.method = req.method.or(state.method);
        self.store_state(&id, spec, state, editable)
    }

    /// Removes a user-added agent; a built-in or file entry is only disabled.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent.
    pub fn remove(self: &Arc<Self>, id: &AgentId) -> Result<(), HttpError> {
        let (spec, mut state, editable) = self.snapshot(id)?;
        if !editable {
            state.enabled = false;
            self.store_state(id, spec, state, false)?;
            return Ok(());
        }
        self.store.delete_agent_def(id)?;
        self.secrets.delete_agent(id);
        self.lock().retain(|e| e.spec.id != *id);
        publish(&self.hub, CatalogEvent::AgentRemoved { agent_id: id.clone() });
        Ok(())
    }

    /// Pins an installed version (or clears the pin) and sets the update hold.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent or version.
    pub fn pin(self: &Arc<Self>, req: PinRequest) -> Result<CatalogEntry, HttpError> {
        let (spec, mut state, editable) = self.snapshot(&req.agent_id)?;
        match &req.version {
            Some(version) => {
                crate::catalog::pin::validate_version(version)?;
                self.installer.set_active(&req.agent_id, version).map_err(|err| install_error(&err))?;
            }
            None if state.pinned_version.is_some() => {
                crate::catalog::pin::check_unpin(&req.agent_id, req.confirm.as_deref())?;
            }
            None => {}
        }
        state.pinned_version = req.version;
        state.hold = req.hold;
        self.store_state(&req.agent_id, spec, state, editable)
    }

    /// Starts an install job for the requested version (the entry's pin by default). The installer checks
    /// `confirm`, the checksums and the built version, and verifies before activating.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent, `Conflict` for a disabled one.
    pub fn install(self: &Arc<Self>, req: InstallRequest) -> Result<JobView, HttpError> {
        let (spec, state, _) = self.snapshot(&req.agent_id)?;
        if !state.enabled {
            return Err(HttpError::new(ErrorCode::Conflict, "the agent is disabled"));
        }
        crate::catalog::pin::check_install(state.pinned_version.as_deref(), req.version.as_deref())?;
        let opts = InstallOptions {
            method: req.method.or(state.method),
            version: req.version.clone(),
            accept_unreviewed: req.accept_unreviewed,
            offline: false,
            confirm: req.confirm,
            accept_unverified: req.accept_unverified,
        };
        let installer = Arc::clone(&self.installer);
        let handle = self.jobs.submit(req.agent_id.clone(), JobKind::Install, move |ctx| async move {
            installer.install(&spec, opts, None, &ctx).await
        });
        let (service, id, waiter) = (Arc::clone(self), req.agent_id, handle.clone());
        tokio::spawn(async move {
            let _ = waiter.wait().await;
            service.refresh(&id, PreflightLevel::Local).await;
        });
        Ok(handle.view())
    }

    /// Removes one installed version, or all of them.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent or version, `Conflict` for the only active version or a busy agent.
    pub async fn uninstall(self: &Arc<Self>, req: UninstallRequest) -> Result<(), HttpError> {
        self.snapshot(&req.agent_id)?;
        let installer = Arc::clone(&self.installer);
        let (id, version) = (req.agent_id.clone(), req.version.clone());
        let done = tokio::task::spawn_blocking(move || installer.uninstall(&id, version.as_deref()))
            .await
            .map_err(|_| HttpError::internal())?;
        done.map_err(|err| install_error(&err))?;
        self.refresh(&req.agent_id, PreflightLevel::Local).await;
        Ok(())
    }

    /// Checks one entry now, up to `level`.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent.
    pub async fn preflight(&self, id: &AgentId, level: PreflightLevel) -> Result<AgentStatus, HttpError> {
        self.refresh(id, level).await.ok_or_else(|| unknown(id))
    }

    /// Looks for newer versions of installed agents. `catalog.update_check = never` answers without any request.
    pub async fn updates(&self, req: UpdatesRequest) -> UpdatesResponse {
        let checked_at_ms = now_ms();
        let never = self
            .store
            .get_setting("catalog.update_check")
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_owned))
            == Some("never".to_owned());
        let mut out = UpdatesResponse { offers: Vec::new(), checked_at_ms, offline: false };
        if never {
            return out;
        }
        let targets: Vec<Entry> = self
            .lock()
            .iter()
            .filter(|e| {
                req.agent_id.as_ref().is_none_or(|id| *id == e.spec.id)
                    && !e.state.hold
                    && e.state.pinned_version.is_none()
            })
            .cloned()
            .collect();
        for entry in targets {
            let Some(record) = self.installer.installed(&entry.spec.id) else { continue };
            match self.update_checker().check(&entry.spec, Some(&record)).await {
                Ok(check) if check.offline => out.offline = true,
                Ok(check) => out
                    .offers
                    .extend(check.offer.map(|offer| UpdateRow { agent_id: entry.spec.id.clone(), offer })),
                Err(err) => tracing::debug!(agent = %entry.spec.id, error = %err, "update check failed"),
            }
        }
        out
    }

    /// Stops a running or queued job. Returns whether there was one.
    #[must_use]
    pub fn cancel_job(&self, job_id: &str) -> bool {
        self.jobs.cancel(job_id)
    }

    fn snapshot(&self, id: &AgentId) -> Result<(AgentSpec, dirigent_types::AgentState, bool), HttpError> {
        let entries = self.lock();
        let entry = entries.iter().find(|e| e.spec.id == *id).ok_or_else(|| unknown(id))?;
        Ok((entry.spec.clone(), entry.state.clone(), entry.editable))
    }

    /// Persists `spec` (user-added agents) and `state`, replaces the entry, publishes it and re-checks it.
    fn store_state(
        self: &Arc<Self>,
        id: &AgentId,
        spec: AgentSpec,
        state: dirigent_types::AgentState,
        editable: bool,
    ) -> Result<CatalogEntry, HttpError> {
        if editable {
            let now = now_ms();
            let row = AgentDefRow {
                id: id.clone(),
                source: spec.source,
                spec: spec.clone(),
                created_at_ms: now,
                updated_at_ms: now,
            };
            self.store.put_agent_def(&row)?;
        }
        self.store.put_agent_state(id, &state)?;
        let view = {
            let mut entries = self.lock();
            let entry = entries.iter_mut().find(|e| e.spec.id == *id).ok_or_else(|| unknown(id))?;
            entry.spec = spec;
            entry.state = state;
            entry.view()
        };
        publish(&self.hub, CatalogEvent::Agent(Box::new(view.clone())));
        self.spawn_refresh(id);
        Ok(view)
    }
}

fn valid_secret_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}
