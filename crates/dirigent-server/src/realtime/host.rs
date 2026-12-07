//! The tools of the companion as the server runs them (P5 decision D10). Each call that runs writes one entry of the
//! orchestration audit log with `source = "voice"` (the timeline of the companion; see the commit notes).

use async_trait::async_trait;
use dirigent_history::SearchQuery;
use dirigent_store::orch::AuditAction;
use dirigent_types::{Actor, ProjectId, TaskId, UserId};
use dirigent_voice::realtime::{Tool, ToolError, ToolHost};
use serde_json::{Value, json};

use crate::app::AppState;

/// Sessions a `search_sessions` call returns at most.
const SEARCH_LIMIT: usize = 5;
/// Branch voice tasks are based on, the same default the forge pick-up uses.
const BASE_BRANCH: &str = "main";
/// The one local user of this server (the caller of every route).
const LOCAL_USER: &str = "local";

/// Runs the three tools against the server state.
pub(crate) struct VoiceTools {
    state: AppState,
}

impl VoiceTools {
    pub(crate) fn new(state: AppState) -> Self {
        Self { state }
    }

    async fn search(&self, query: &str) -> Result<Value, ToolError> {
        let mut search = SearchQuery::new(query);
        search.limit = SEARCH_LIMIT;
        let history = std::sync::Arc::clone(&self.state.history);
        let found = tokio::task::spawn_blocking(move || {
            history
                .service()
                .map(|service| service.search(&search))
                .transpose()
                .map_err(|_| ToolError::Failed("search_failed"))
        })
        .await
        .map_err(|_| ToolError::Failed("internal"))??;
        let hits: Vec<Value> = found
            .unwrap_or_default()
            .iter()
            .map(|r| {
                json!({ "session": r.entry.meta.key.to_string(), "title": r.entry.meta.title, "updated_at_ms": r.entry.meta.updated_at_ms })
            })
            .collect();
        Ok(json!({ "sessions": hits }))
    }

    async fn discuss(&self, task_id: &str) -> Result<Value, ToolError> {
        let store = std::sync::Arc::clone(&self.state.store);
        let id = TaskId::new(task_id);
        let row = tokio::task::spawn_blocking(move || store.orch().task_row(&id))
            .await
            .map_err(|_| ToolError::Failed("internal"))?
            .map_err(|_| ToolError::Failed("internal"))?;
        let row = row.ok_or(ToolError::Failed("not_found"))?;
        Ok(json!({ "title": row.title, "state": row.state, "base_branch": row.base_branch }))
    }

    /// The project of a voice task: `general.default_project`, else the only project, else none.
    async fn project(&self) -> Result<ProjectId, ToolError> {
        if let Some(default) = self.state.settings.get().general.default_project.clone() {
            return Ok(default);
        }
        let store = std::sync::Arc::clone(&self.state.store);
        let projects = tokio::task::spawn_blocking(move || store.list_projects())
            .await
            .map_err(|_| ToolError::Failed("internal"))?
            .map_err(|_| ToolError::Failed("internal"))?;
        match projects.as_slice() {
            [only] => Ok(only.id.clone()),
            _ => Err(ToolError::Failed("no_project")),
        }
    }

    async fn start(&self, agent_id: &str, prompt: &str) -> Result<Value, ToolError> {
        if !self.state.agents.iter().any(|driver| driver.info().id.as_str() == agent_id) {
            return Err(ToolError::Failed("unknown_agent"));
        }
        let project = self.project().await?;
        let orch = self.state.orch.as_ref().ok_or(ToolError::Failed("orch_unavailable"))?;
        let actor = Actor::User(UserId::new(LOCAL_USER));
        let id = orch
            .tasks
            .create_from_voice(project, prompt, BASE_BRANCH, actor)
            .await
            .map_err(|_| ToolError::Failed("task_refused"))?;
        Ok(json!({ "task_id": id.as_str() }))
    }

    /// Writes the timeline entry of one call. A failed write is logged, not fatal: the call has already run.
    async fn record(&self, tool: &Tool, outcome: &Result<Value, ToolError>) {
        let task = outcome.as_ref().ok().and_then(|v| v.get("task_id")).cloned();
        let result = match outcome {
            Ok(_) => "ok",
            Err(error) => error.code(),
        };
        let payload = json!({ "source": "voice", "tool": tool.name(), "outcome": result, "task_id": task });
        let store = std::sync::Arc::clone(&self.state.store);
        let subject = tool.name();
        let write = tokio::task::spawn_blocking(move || {
            store.orch_audit().record(
                Actor::User(UserId::new(LOCAL_USER)),
                AuditAction::VoiceTool,
                subject,
                &payload,
            )
        })
        .await;
        if !matches!(write, Ok(Ok(_))) {
            tracing::warn!(tool = tool.name(), "writing the voice timeline entry failed");
        }
    }
}

#[async_trait]
impl ToolHost for VoiceTools {
    async fn execute(&self, tool: &Tool) -> Result<Value, ToolError> {
        let outcome = match tool {
            Tool::SearchSessions { query } => self.search(query).await,
            Tool::DiscussTask { task_id } => self.discuss(task_id).await,
            Tool::StartTask { agent_id, prompt } => self.start(agent_id, prompt).await,
        };
        self.record(tool, &outcome).await;
        outcome
    }
}
