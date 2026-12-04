//! The ACP registry and the add dialog: refresh, listing, validation and adding by registry id, distribution JSON or
//! command line.

use std::collections::HashSet;
use std::sync::Arc;

use dirigent_catalog::import::{
    CommandOptions, ImportError, RegistryClient, registry_to_spec, registry_views, spec_from_command_line,
    spec_from_distribution,
};
use dirigent_catalog::{Catalog, PlatformKey};
use dirigent_protocol::api::{AddAgentRequest, ErrorCode, Lint, RegistryListResponse, ValidateResponse};
use dirigent_types::{AgentSource, AgentSpec, CatalogEntry, CatalogEvent, RegistryInfo};

use super::CatalogService;
use crate::catalog::events::publish;
use crate::error::HttpError;

/// The ACP registry's current document.
pub const DEFAULT_REGISTRY_URL: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// A spec ready to be added, with what the dialog shows about it.
struct Prepared {
    spec: AgentSpec,
    source: AgentSource,
    lints: Vec<Lint>,
}

fn invalid(err: &ImportError) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, err.to_string())
}

impl CatalogService {
    /// Fetches the registry. An unreachable registry is not an error: the answer says `offline` and the last
    /// snapshot stays in use. Publishes the new state.
    pub async fn refresh_registry(&self) -> RegistryInfo {
        let info = match self.registry_client() {
            Some(client) => client.refresh().await,
            None => RegistryInfo {
                fetched_at_ms: None,
                count: 0,
                offline: true,
                error: Some("no registry client".into()),
            },
        };
        publish(&self.hub, CatalogEvent::Registry(info.clone()));
        info
    }

    /// The registry snapshot as the add dialog lists it, with whether each agent runs on this host.
    #[must_use]
    pub fn registry_list(&self) -> RegistryListResponse {
        let doc = self.registry_client().and_then(RegistryClient::snapshot);
        let info = RegistryInfo {
            fetched_at_ms: None,
            count: doc.as_ref().map_or(0, |d| d.agents.len()),
            offline: false,
            error: None,
        };
        let (Some(doc), Some(host)) = (doc, PlatformKey::host()) else {
            return RegistryListResponse { info, agents: Vec::new() };
        };
        let added: HashSet<String> = self.lock().iter().filter_map(|e| e.spec.registry_id.clone()).collect();
        RegistryListResponse { info, agents: registry_views(&doc, &host, Catalog::builtin(), &added) }
    }

    /// Whether the stored `catalog.mirror` setting allows plain http to loopback and private hosts.
    fn mirror_allows_http(&self) -> bool {
        matches!(
            self.store.get_setting("catalog.mirror"),
            Ok(Some(serde_json::Value::Object(map)))
                if map.get("allow_http").and_then(serde_json::Value::as_bool) == Some(true)
        )
    }

    fn prepare_add(&self, req: &AddAgentRequest) -> Result<Prepared, HttpError> {
        let host = PlatformKey::host()
            .ok_or_else(|| HttpError::new(ErrorCode::Unsupported, "this platform is not supported"))?;
        match req {
            AddAgentRequest::Registry { registry_id, accept_unverified, .. } => {
                let doc = self.registry_client().and_then(RegistryClient::snapshot);
                let agent = doc
                    .as_ref()
                    .and_then(|d| d.agents.iter().find(|a| a.id == *registry_id))
                    .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "no such registry agent"))?;
                let loopback = self.mirror_allows_http();
                let imported =
                    registry_to_spec(agent, &host, Catalog::builtin(), loopback).map_err(|e| invalid(&e))?;
                if !imported.unpinned.is_empty() {
                    let why = "the registry names a package without a version";
                    return Err(HttpError::new(ErrorCode::BadRequest, why));
                }
                if imported.missing_checksums > 0 && !accept_unverified {
                    let why = "a download has no checksum; accept_unverified is needed";
                    return Err(HttpError::new(ErrorCode::BadRequest, why));
                }
                Ok(Prepared { spec: imported.spec, source: AgentSource::Registry, lints: Vec::new() })
            }
            AddAgentRequest::Distribution { id, name, distribution, version, .. } => {
                let loopback = self.mirror_allows_http();
                let spec =
                    spec_from_distribution(id, name, distribution, version.as_deref(), &host, loopback)
                        .map_err(|e| invalid(&e))?;
                Ok(Prepared { spec, source: AgentSource::Distribution, lints: Vec::new() })
            }
            AddAgentRequest::Command { id, name, command_line, env, path_map, client_fs } => {
                let opts = CommandOptions { client_fs: *client_fs, path_map: path_map.clone() };
                let (spec, lints) = spec_from_command_line(id, name, command_line, env.clone(), opts)
                    .map_err(|e| invalid(&e))?;
                let lints = lints.into_iter().map(|l| Lint { level: l.level, message: l.message }).collect();
                Ok(Prepared { spec, source: AgentSource::Command, lints })
            }
        }
    }

    fn custom_allowed(&self, req: &AddAgentRequest) -> Result<(), HttpError> {
        let setting = self.store.get_setting("agents.allow_custom").ok().flatten();
        let allowed = setting.and_then(|v| v.as_bool()).unwrap_or(true);
        if !allowed && !matches!(req, AddAgentRequest::Registry { .. }) {
            return Err(HttpError::new(
                ErrorCode::Forbidden,
                "custom agents are turned off (agents.allow_custom)",
            ));
        }
        Ok(())
    }

    /// Checks a request to add an agent without saving anything.
    #[must_use]
    pub fn validate(&self, req: &AddAgentRequest) -> ValidateResponse {
        match self.custom_allowed(req).and_then(|()| self.prepare_add(req)) {
            Ok(p) => {
                let clash = super::ops::name_taken(&self.lock(), &p.spec);
                let errors =
                    if clash { vec![format!("the name {} is already taken", p.spec.id)] } else { Vec::new() };
                ValidateResponse { ok: errors.is_empty(), errors, lints: p.lints, preview: Some(p.spec) }
            }
            Err(err) => {
                ValidateResponse { ok: false, errors: vec![err.0.message], lints: Vec::new(), preview: None }
            }
        }
    }

    /// Adds an agent from a registry id, distribution JSON or command line.
    ///
    /// # Errors
    ///
    /// `Forbidden` when custom agents are off, `NotFound` for an unknown registry agent, `BadRequest` for anything
    /// the catalog rules refuse and for a taken name.
    pub fn add(self: &Arc<Self>, req: &AddAgentRequest) -> Result<CatalogEntry, HttpError> {
        self.custom_allowed(req)?;
        let prepared = self.prepare_add(req)?;
        self.add_spec(prepared.spec, prepared.source)
    }
}
