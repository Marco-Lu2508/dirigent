//! A scripted driver for the XP-SV tests: records every session command and admin request it receives and answers
//! from fixed data, so the tests can tell what the server passed through.
//!
//! Triggers: a control, subagent or question id (or profile name) of `unsupported`, `busy`, `closed`, `reject`,
//! `auth` or `down` makes the driver answer with the matching `DriverError`.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::{Arc, Mutex, PoisonError};

use dirigent_drivers::{
    AgentDriver, AgentRequest, AgentResponse, DriverError, SessionCommand, SessionHandle, StartSession,
};
use dirigent_types::{
    AgentCapabilities, AgentEvent, AgentId, AgentInfo, AgentProfile, AgentProtocol, ExtensionResult,
    MemorySnapshot, ModelCatalog, RosterEntry, SessionEventKind, SessionState, SkillDocument,
};
use futures::future::BoxFuture;
use tokio::sync::{broadcast, mpsc};

/// What a session command carried, reduced to comparable text.
pub type Log<T> = Arc<Mutex<Vec<T>>>;

/// What a test can read and drive after the server owns the driver.
#[derive(Clone)]
pub struct Probe {
    pub requests: Log<(Option<String>, AgentRequest)>,
    pub commands: Log<String>,
    pub events: broadcast::Sender<AgentEvent>,
    pub roster: Vec<RosterEntry>,
}

/// The scripted driver.
pub struct XpDriver {
    info: AgentInfo,
    /// Whether `agent_request` is implemented; `false` answers `Unsupported`.
    pub admin: bool,
    pub requests: Log<(Option<String>, AgentRequest)>,
    pub commands: Log<String>,
    pub events: broadcast::Sender<AgentEvent>,
    /// The roster every `Roster` request answers.
    pub roster: Vec<RosterEntry>,
}

impl XpDriver {
    pub fn new(id: &str, admin: bool) -> Self {
        let roster: Vec<RosterEntry> = serde_json::from_value(serde_json::json!([
            { "key": "k1", "name": "worker", "status": "idle" }
        ]))
        .expect("roster fixture");
        Self {
            info: AgentInfo {
                id: AgentId::new(id),
                name: id.to_owned(),
                protocol: AgentProtocol::Acp,
                available: true,
                description: None,
                runtime: None,
            },
            admin,
            requests: Arc::default(),
            commands: Arc::default(),
            events: broadcast::channel(4).0,
            roster,
        }
    }

    /// Handles a test keeps after the driver is boxed.
    pub fn probe(&self) -> Probe {
        Probe {
            requests: Arc::clone(&self.requests),
            commands: Arc::clone(&self.commands),
            events: self.events.clone(),
            roster: self.roster.clone(),
        }
    }

    pub fn arc(self) -> Arc<dyn AgentDriver> {
        Arc::new(self)
    }
}

fn record<T>(log: &Log<T>, item: T) {
    log.lock().unwrap_or_else(PoisonError::into_inner).push(item);
}

/// The error a trigger word stands for.
fn scripted_error(word: &str) -> Option<DriverError> {
    Some(match word {
        "unsupported" => DriverError::Unsupported("that".to_owned()),
        "busy" => DriverError::Busy,
        "closed" => DriverError::Closed,
        "reject" => DriverError::Rejected("no".to_owned()),
        "auth" => DriverError::AuthRequired { methods: Vec::new(), provider: None },
        "down" => DriverError::Exited("gone".to_owned()),
        _ => return None,
    })
}

fn answer<T>(word: &str, ok: T) -> Result<T, DriverError> {
    scripted_error(word).map_or(Ok(ok), Err)
}

impl AgentDriver for XpDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        let log = Arc::clone(&self.commands);
        Box::pin(async move {
            let (commands, mut rx) = mpsc::channel::<SessionCommand>(16);
            let (events, events_rx) = mpsc::channel(16);
            let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
            tokio::spawn(async move {
                let _keep = events;
                while let Some(command) = rx.recv().await {
                    session_command(&log, command);
                }
            });
            Ok(SessionHandle {
                capabilities: AgentCapabilities::default(),
                agent_session_id: None,
                commands,
                events: events_rx,
            })
        })
    }

    fn agent_events(&self) -> Option<broadcast::Receiver<AgentEvent>> {
        Some(self.events.subscribe())
    }

    fn agent_request(
        &self,
        profile: Option<String>,
        request: AgentRequest,
    ) -> BoxFuture<'_, Result<AgentResponse, DriverError>> {
        record(&self.requests, (profile.clone(), request.clone()));
        let result = if self.admin {
            let word = profile.as_deref().unwrap_or_default();
            answer(word, self.respond(&request))
        } else {
            Err(DriverError::Unsupported(request.feature_name().to_owned()))
        };
        Box::pin(async move { result })
    }
}

impl XpDriver {
    fn respond(&self, request: &AgentRequest) -> AgentResponse {
        match request {
            AgentRequest::Roster => AgentResponse::Roster(self.roster.clone()),
            AgentRequest::SavedSessions { .. } => {
                AgentResponse::SavedSessions(dirigent_types::SavedSessionPage::default())
            }
            AgentRequest::Factory { .. } => {
                AgentResponse::Factory(dirigent_types::FactoryOverview::default())
            }
            AgentRequest::Schedules => AgentResponse::Schedules(Vec::new()),
            AgentRequest::SaveSchedule(draft) => AgentResponse::Schedule(
                serde_json::from_value(serde_json::json!({
                    "id": "job-1", "schedule": draft.schedule, "prompt": draft.prompt, "status": "active"
                }))
                .expect("job fixture"),
            ),
            AgentRequest::ScheduleRuns { .. } => AgentResponse::ScheduleRuns(Vec::new()),
            AgentRequest::Profiles => AgentResponse::Profiles(vec![profile("default")]),
            AgentRequest::SaveProfile { name, .. } => AgentResponse::Profile(profile(name)),
            AgentRequest::Skills => AgentResponse::Skills(Vec::new()),
            AgentRequest::Skill { skill_id } | AgentRequest::SaveSkill { skill_id, .. } => {
                AgentResponse::Skill(SkillDocument { id: skill_id.clone(), content: "# skill".to_owned() })
            }
            AgentRequest::Memory | AgentRequest::SaveMemory { .. } | AgentRequest::DeleteMemory { .. } => {
                AgentResponse::Memory(MemorySnapshot::default())
            }
            AgentRequest::Models => AgentResponse::Models(ModelCatalog::default()),
            AgentRequest::ScheduleAction { .. }
            | AgentRequest::DeleteProfile { .. }
            | AgentRequest::ToggleSkill { .. } => AgentResponse::Done,
        }
    }
}

fn profile(name: &str) -> AgentProfile {
    AgentProfile { name: name.to_owned(), is_default: name == "default", description: None, model: None }
}

/// Records one session command and answers it.
fn session_command(log: &Log<String>, command: SessionCommand) {
    match command {
        SessionCommand::SetControl { control_id, value, reply } => {
            record(log, format!("control {control_id} {value:?}"));
            let _ = reply.send(answer(&control_id, ()));
        }
        SessionCommand::AnswerQuestion { request_id, answer: resolution, reply } => {
            record(log, format!("question {request_id} {resolution:?}"));
            let _ = reply.send(answer(request_id.as_str(), ()));
        }
        SessionCommand::Subagent { subagent_id, action, reply } => {
            record(log, format!("subagent {subagent_id} {action:?}"));
            let _ = reply.send(answer(&subagent_id, ()));
        }
        SessionCommand::Extension { command, reply } => {
            record(log, format!("extension {command:?}"));
            let _ = reply.send(Ok(ExtensionResult::Done));
        }
        other => {
            let what = other.name();
            other.refuse(DriverError::Unsupported(what.to_owned()));
        }
    }
}

/// What the driver recorded, oldest first.
pub fn snapshot<T: Clone>(log: &Log<T>) -> Vec<T> {
    log.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The wire name of an error code (`not_found`, `unsupported`, ...).
pub fn code_name(error: &dirigent_protocol::api::ApiError) -> String {
    serde_json::to_value(error.code).expect("code").as_str().expect("string").to_owned()
}
