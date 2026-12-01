//! Hermes admin over `agent_request` (HM-H7): skills, memory, cron jobs and the model catalog, read and written through
//! the native HTTP routes of the instance's gateway. Profiles are listed by `hermes.rs`; profile writes are not
//! supported yet and answer `Unsupported`.
//!
//! Placement: the task spec (`P1-hermes-tasks.md`, H7) names `dirigent-server`; the schedule names this crate because
//! `agent_request` is a driver method, so the Hermes calls live with the driver. Writes go to Hermes only, never to its
//! files; Hermes' own error text reaches the caller unchanged.

mod cron;

use std::sync::Arc;

use dirigent_hermes::gateway::{LearningGraph, MemoryNode, ModelOptions, SkillContent, SkillRow};
use dirigent_hermes::{HermesError, Method, NativeHttp};
use dirigent_types::{
    MemoryEntry, MemoryScope, MemorySnapshot, ModelCatalog, ModelEntry, ModelProvider, SkillDocument,
    SkillSummary,
};
use serde_json::{Value, json};

use super::HermesDriver;
use crate::{AgentRequest, AgentResponse, DriverError};

/// Serves one admin request of a Hermes driver for `profile` (`None` is the default profile).
pub(super) async fn serve(
    driver: &HermesDriver,
    profile: Option<String>,
    request: AgentRequest,
) -> Result<AgentResponse, DriverError> {
    match request {
        AgentRequest::Roster
        | AgentRequest::SavedSessions { .. }
        | AgentRequest::Factory { .. }
        | AgentRequest::Profiles
        | AgentRequest::SaveProfile { .. }
        | AgentRequest::DeleteProfile { .. } => {
            Err(DriverError::Unsupported(request.feature_name().to_owned()))
        }
        other => {
            let profile = driver.profile_of(profile.as_deref())?;
            let http = driver.instance.http().await.map_err(failure)?;
            Admin { http, profile }.run(other).await
        }
    }
}

/// The gateway client of one request, bound to its profile.
struct Admin {
    http: Arc<NativeHttp>,
    profile: String,
}

impl Admin {
    async fn run(&self, request: AgentRequest) -> Result<AgentResponse, DriverError> {
        // The operation and profile only: never the skill, memory or prompt text of the request.
        tracing::debug!(profile = %self.profile, "hermes admin request");
        match request {
            AgentRequest::Skills => self.skills().await.map(AgentResponse::Skills),
            AgentRequest::Skill { skill_id } => self.skill(&skill_id).await.map(AgentResponse::Skill),
            AgentRequest::SaveSkill { skill_id, content } => {
                self.send(Method::PUT, "/api/skills/content", json!({"name": skill_id, "content": content}))
                    .await?;
                Ok(AgentResponse::Done)
            }
            AgentRequest::ToggleSkill { skill_id, enabled } => {
                self.send(Method::PUT, "/api/skills/toggle", json!({"name": skill_id, "enabled": enabled}))
                    .await?;
                Ok(AgentResponse::Done)
            }
            AgentRequest::Memory => self.memory().await.map(AgentResponse::Memory),
            AgentRequest::SaveMemory { entry_id, text } => {
                self.send(Method::PUT, "/api/learning/node", json!({"id": entry_id, "content": text}))
                    .await?;
                Ok(AgentResponse::Done)
            }
            AgentRequest::DeleteMemory { entry_id } => {
                self.send(Method::DELETE, "/api/learning/node", json!({"id": entry_id})).await?;
                Ok(AgentResponse::Done)
            }
            AgentRequest::Models => self.models().await.map(AgentResponse::Models),
            cron_request => self.cron(cron_request).await,
        }
    }

    /// `GET path` on the profile's gateway.
    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, DriverError> {
        self.http.get(path, &self.profile).await.map_err(failure)
    }

    /// Sends `body` with `method` to `path` on the profile's gateway and decodes Hermes' answer as `R`.
    async fn send_as<R: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<R, DriverError> {
        self.http.send::<Value, R>(method, path, &self.profile, body).await.map_err(failure)
    }

    /// Sends `body` with `method` to `path` on the profile's gateway; Hermes' answer is not needed.
    async fn send(&self, method: Method, path: &str, body: Value) -> Result<(), DriverError> {
        self.send_as::<Value>(method, path, &body).await.map(drop)
    }

    async fn skills(&self) -> Result<Vec<SkillSummary>, DriverError> {
        let rows: Vec<SkillRow> = self.get("/api/skills").await?;
        Ok(rows
            .into_iter()
            .map(|row| SkillSummary {
                id: row.name.clone(),
                name: row.name,
                category: row.category,
                description: (!row.description.is_empty()).then_some(row.description),
                enabled: row.enabled,
                locked: row.locked,
            })
            .collect())
    }

    async fn skill(&self, skill_id: &str) -> Result<SkillDocument, DriverError> {
        let path = format!("/api/skills/content?name={}", encode(skill_id));
        let found: SkillContent = self.get(&path).await?;
        Ok(SkillDocument { id: skill_id.to_owned(), content: found.content })
    }

    /// The memory entries of the learning graph, each with the id Hermes gave its node and its full text.
    async fn memory(&self) -> Result<MemorySnapshot, DriverError> {
        let graph: LearningGraph = self.get("/api/learning/graph").await?;
        let mut entries = Vec::new();
        for node in graph.nodes.iter().filter(|node| node.kind == "memory") {
            let detail: MemoryNode = self.get(&format!("/api/learning/node?id={}", encode(&node.id))).await?;
            let scope = if node.memory_source.as_deref() == Some("profile") {
                MemoryScope::User
            } else {
                MemoryScope::Agent
            };
            entries.push(MemoryEntry { id: node.id.clone(), scope, text: detail.content });
        }
        Ok(MemorySnapshot { entries, limits: Vec::new() })
    }

    async fn models(&self) -> Result<ModelCatalog, DriverError> {
        let options: ModelOptions = self.get("/api/model/options").await?;
        let providers = options
            .providers
            .into_iter()
            .map(|provider| ModelProvider {
                id: provider.slug,
                name: provider.name,
                authenticated: provider.authenticated.unwrap_or(false),
                models: provider
                    .models
                    .into_iter()
                    .map(|model| ModelEntry { name: model.clone(), id: model, context_window: None })
                    .collect(),
            })
            .collect();
        Ok(ModelCatalog { providers })
    }
}

/// Maps a gateway failure: a status of 400 or more from Hermes carries its own text, passed on unchanged.
fn failure(error: HermesError) -> DriverError {
    match error {
        HermesError::Protocol(message) if message.starts_with("Hermes answered HTTP") => {
            let detail = message.split_once(": ").map_or(message.as_str(), |(_, detail)| detail);
            DriverError::Rejected(detail.to_owned())
        }
        other => DriverError::Protocol(other.to_string()),
    }
}

/// Percent-encodes everything outside the unreserved set, so an id cannot add a query parameter.
fn encode(text: &str) -> String {
    text.bytes()
        .flat_map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                vec![char::from(byte)]
            } else {
                format!("%{byte:02X}").chars().collect()
            }
        })
        .collect()
}
