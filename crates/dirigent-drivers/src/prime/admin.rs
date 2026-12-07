//! Agent-level state: the daemon-wide event forwarder, `agent_request`, and the conversions of heartbeat jobs and
//! slash commands that sessions share.

use std::fmt::Write as _;
use std::sync::Arc;

use dirigent_prime::map::{AgentFrame as MapFrame, map_agent_frame};
use dirigent_prime::wire::inbound::RosterUpdate;
use dirigent_prime::wire::{Command, RosterEntryWire};
use dirigent_prime::{AgentFrame, PrimeClient};
use dirigent_types::{
    AgentEvent, AgentEventKind, AgentRuntimeStatus, AutonomyCommand, FactoryOverview, FactoryRun,
    GoalCommand, HeartbeatCommand, RosterEntry, SavedSession, SavedSessionPage, ScheduleAction,
    ScheduleDelivery, ScheduleStatus, ScheduledJob,
};
use serde_json::Value;
use tokio::sync::{broadcast, watch};

use super::Core;
use super::commands::client_error;
use crate::{AgentRequest, AgentResponse, DriverError};

/// Forwards daemon-wide frames as agent events until the driver is dropped: status, the roster snapshot and
/// its updates, heartbeat and model catalog changes. A reconnect or a lagging receiver takes a fresh snapshot.
pub(super) fn spawn_forwarder(core: Arc<Core>, client: PrimeClient, mut alive: watch::Receiver<()>) {
    // Subscribe before the roster snapshot, so no update falls between them.
    let mut frames = client.agent_frames();
    let weak = Arc::downgrade(&core);
    drop(core);
    tokio::spawn(async move {
        let send = |kind: AgentEventKind| {
            if let Some(core) = weak.upgrade() {
                let _ = core.agent_events.send(AgentEvent { agent_id: core.config.info.id.clone(), kind });
            }
        };
        send(status(&client, true, None));
        snapshot(&client, &send).await;
        loop {
            let frame = tokio::select! {
                frame = frames.recv() => frame,
                _ = alive.changed() => return,
            };
            match frame {
                Ok(AgentFrame::Roster(update)) => {
                    send_mapped(&MapFrame::Roster(update), &send);
                }
                Ok(AgentFrame::HeartbeatsChanged) => send(AgentEventKind::SchedulesChanged),
                Ok(AgentFrame::ModelCatalogChanged) => send(AgentEventKind::ModelCatalogChanged),
                Ok(AgentFrame::Closing(closing)) => {
                    send(status(&client, false, Some(format!("Prime daemon closing ({})", closing.reason))));
                }
                Ok(AgentFrame::Reconnected { .. }) => {
                    send(status(&client, true, None));
                    snapshot(&client, &send).await;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => snapshot(&client, &send).await,
                Err(broadcast::error::RecvError::Closed) => return,
                Ok(_) => {}
            }
        }
    });
}

fn send_mapped(frame: &MapFrame, send: &impl Fn(AgentEventKind)) {
    if let Some(kind) = map_agent_frame(frame) {
        send(kind);
    }
}

fn status(client: &PrimeClient, connected: bool, message: Option<String>) -> AgentEventKind {
    let hello = client.hello();
    AgentEventKind::Status(AgentRuntimeStatus {
        connected,
        version: hello.app_version.clone(),
        features: super::features(&hello),
        message,
    })
}

/// Subscribes to the roster and sends its snapshot as a resync.
async fn snapshot(client: &PrimeClient, send: &impl Fn(AgentEventKind)) {
    if !client.hello().server_capabilities.iter().any(|c| c == "agent_roster") {
        return;
    }
    match roster(client).await {
        Ok(changed) => send(AgentEventKind::RosterUpdated { changed, removed: Vec::new(), resync: true }),
        Err(error) => tracing::debug!(%error, "Prime roster snapshot failed"),
    }
}

/// The current roster (`roster_subscribe` answers it; subscribing twice is harmless).
async fn roster(client: &PrimeClient) -> Result<Vec<RosterEntry>, DriverError> {
    let data =
        client.request(Command::RosterSubscribe).await.map_err(|e| client_error(e, "a session roster"))?;
    let rows = data.get("roster").and_then(Value::as_array).cloned().unwrap_or_default();
    let changed: Vec<RosterEntryWire> =
        rows.into_iter().filter_map(|r| serde_json::from_value(r).ok()).collect();
    match map_agent_frame(&MapFrame::Roster(RosterUpdate { changed, removed: Vec::new(), resync: true })) {
        Some(AgentEventKind::RosterUpdated { changed, .. }) => Ok(changed),
        _ => Ok(Vec::new()),
    }
}

/// Serves an `agent_request`.
pub(super) async fn request(core: Arc<Core>, request: AgentRequest) -> Result<AgentResponse, DriverError> {
    let client = core.client().await?;
    let has = |name: &str| client.hello().server_capabilities.iter().any(|c| c == name);
    match request {
        AgentRequest::Roster if has("agent_roster") => Ok(AgentResponse::Roster(roster(&client).await?)),
        AgentRequest::SavedSessions { cwd, cursor } => {
            let command = Command::ListSavedSessions { cwd, session_dir: None, limit: None, cursor };
            let data = client.request(command).await.map_err(|e| client_error(e, "saved sessions"))?;
            Ok(AgentResponse::SavedSessions(saved_page(&data)))
        }
        AgentRequest::Factory { handle } if has("factory_activity") => {
            let command = Command::FactoryActivity {
                active_session_id: handle,
                action: "overview".to_owned(),
                run_id: None,
                spec_id: None,
                timeout_ms: None,
            };
            let data = client.request(command).await.map_err(|e| client_error(e, "factory runs"))?;
            Ok(AgentResponse::Factory(factory(&data)))
        }
        AgentRequest::Schedules if has("heartbeat_management") || has("heartbeat_catalog") => {
            let data = client
                .request(Command::HeartbeatsList)
                .await
                .map_err(|e| client_error(e, "scheduled jobs"))?;
            let rows = data.get("heartbeats").and_then(Value::as_array).cloned().unwrap_or_default();
            Ok(AgentResponse::Schedules(rows.iter().filter_map(|r| job(r.get("job").unwrap_or(r))).collect()))
        }
        AgentRequest::ScheduleAction { job_id, owner, action } if has("heartbeat_management") => {
            let action = match action {
                ScheduleAction::Pause => "pause",
                ScheduleAction::Resume => "resume",
                ScheduleAction::Stop => "stop",
                ScheduleAction::RunNow | ScheduleAction::Delete => {
                    return Err(DriverError::Unsupported("running or deleting Prime heartbeats".to_owned()));
                }
            };
            let Some(active_session_id) = owner else {
                return Err(DriverError::Rejected(
                    "a Prime heartbeat action needs the owning session".to_owned(),
                ));
            };
            let command = Command::HeartbeatManage { active_session_id, job_id, action: action.to_owned() };
            client.request(command).await.map_err(|e| client_error(e, "scheduled jobs"))?;
            Ok(AgentResponse::Done)
        }
        other => Err(DriverError::Unsupported(other.feature_name().to_owned())),
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn saved_page(data: &Value) -> SavedSessionPage {
    let rows = data.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default();
    let sessions = rows
        .iter()
        .filter_map(|row| {
            let path = text(row, "path")?;
            Some(SavedSession {
                id: text(row, "id").or_else(|| text(row, "sessionId")).unwrap_or_else(|| path.clone()),
                cwd: text(row, "cwd").unwrap_or_default(),
                name: text(row, "name"),
                modified_at_ms: text(row, "modified").as_deref().and_then(rfc3339_ms).unwrap_or_default(),
                message_count: row.get("messageCount").and_then(Value::as_u64).unwrap_or_default(),
                first_message: text(row, "firstMessage").unwrap_or_default(),
                parent_path: text(row, "parentSessionPath").or_else(|| text(row, "parentPath")),
                path,
            })
        })
        .collect();
    SavedSessionPage { sessions, next_cursor: text(data, "nextCursor") }
}

fn factory(data: &Value) -> FactoryOverview {
    let rows = data.get("runs").and_then(Value::as_array).cloned().unwrap_or_default();
    let runs = rows
        .iter()
        .filter_map(|r| {
            let id = text(r, "id").or_else(|| text(r, "runId"))?;
            let name = text(r, "name").or_else(|| text(r, "specId")).unwrap_or_else(|| id.clone());
            Some(FactoryRun { id, name, status: text(r, "status").unwrap_or_default() })
        })
        .collect();
    let spec_count = data.get("specCount").and_then(Value::as_u64).unwrap_or_default();
    FactoryOverview { runs, spec_count: u32::try_from(spec_count).unwrap_or(u32::MAX) }
}

/// A Prime heartbeat or cron job (`AgentCronJob`) as a scheduled job; `None` for null or an unreadable row.
pub(super) fn job(v: &Value) -> Option<ScheduledJob> {
    let id = text(v, "id")?;
    let schedule = v.get("schedule").map_or_else(String::new, |s| {
        s.as_str().map_or_else(|| text(s, "expression").unwrap_or_default(), str::to_owned)
    });
    Some(ScheduledJob {
        id,
        name: text(v, "label"),
        schedule,
        prompt: text(v, "prompt").unwrap_or_default(),
        status: match v.get("status").and_then(Value::as_str) {
            Some("active") => ScheduleStatus::Active,
            Some("paused") => ScheduleStatus::Paused,
            Some("completed") => ScheduleStatus::Completed,
            Some("cancelled") => ScheduleStatus::Cancelled,
            _ => ScheduleStatus::Other,
        },
        delivery: match v.get("deliveryMode").and_then(Value::as_str) {
            Some("steer") => Some(ScheduleDelivery::Steer),
            Some("follow_up" | "followUp") => Some(ScheduleDelivery::FollowUp),
            _ => None,
        },
        owner: text(v, "activeSessionId"),
        next_run_at_ms: text(v, "nextRunAt").as_deref().and_then(rfc3339_ms),
        last_run_at_ms: text(v, "lastRunAt").as_deref().and_then(rfc3339_ms),
        run_count: v.get("runCount").and_then(Value::as_u64).unwrap_or_default(),
        last_error: text(v, "lastError"),
    })
}

/// Milliseconds since the Unix epoch of an RFC 3339 time.
fn rfc3339_ms(text: &str) -> Option<i64> {
    let at = time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

/// The heartbeat command for a session's heartbeat action.
pub(super) fn heartbeat_command(active_session_id: String, command: HeartbeatCommand) -> Command {
    let update = |action: &str| Command::HeartbeatUpdate {
        active_session_id: active_session_id.clone(),
        action: action.to_owned(),
    };
    match command {
        HeartbeatCommand::Set { schedule, prompt, delivery } => Command::HeartbeatSet {
            active_session_id: active_session_id.clone(),
            schedule,
            prompt,
            delivery_mode: Some(
                if delivery == ScheduleDelivery::FollowUp { "follow_up" } else { "steer" }.to_owned(),
            ),
        },
        HeartbeatCommand::Pause => update("pause"),
        HeartbeatCommand::Resume => update("resume"),
        HeartbeatCommand::Clear => update("clear"),
        HeartbeatCommand::Get => Command::HeartbeatGet { active_session_id },
    }
}

/// The `/goal` slash command for a goal action.
#[must_use]
pub fn goal_text(command: &GoalCommand) -> String {
    match command {
        GoalCommand::Set { objective, token_budget: Some(budget) } => {
            format!("/goal --budget {budget} {objective}")
        }
        GoalCommand::Set { objective, token_budget: None } => format!("/goal {objective}"),
        GoalCommand::Pause => "/goal pause".to_owned(),
        GoalCommand::Resume => "/goal resume".to_owned(),
        GoalCommand::Clear => "/goal clear".to_owned(),
        GoalCommand::Status => "/goal status".to_owned(),
    }
}

/// The `/autonomous` slash command for an autonomy action; unset limits stay unlimited.
pub(super) fn autonomy_text(command: &AutonomyCommand) -> String {
    match command {
        AutonomyCommand::On { limits } => {
            let mut text = "/autonomous on".to_owned();
            let flags = [
                ("--max-continuations", limits.max_continuations),
                ("--max-turns", limits.max_turns),
                ("--max-tokens", limits.max_tokens),
                ("--timeout-ms", limits.timeout_ms),
            ];
            for (flag, value) in flags {
                if let Some(value) = value {
                    let _ = write!(text, " {flag} {value}");
                }
            }
            text
        }
        AutonomyCommand::Off => "/autonomous off".to_owned(),
        AutonomyCommand::Status => "/autonomous status".to_owned(),
    }
}
