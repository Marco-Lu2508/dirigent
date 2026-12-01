//! Attaching: the first attach, re-attach with a resume cursor, resuming a stored binding, and the extras read
//! after every attach (heartbeat, sub-agents, models).

use std::time::Duration;

use dirigent_prime::map::{MapState, map_attach, map_event};
use dirigent_prime::wire::command::AttachCommand;
use dirigent_prime::wire::payload::ErrorCode;
use dirigent_prime::wire::{AttachData, Command, EventWire};
use dirigent_prime::{ClientError, SessionFrame};
use dirigent_types::{
    AgentBinding, ControlChoice, ControlKind, ControlOption, ControlSource, ControlValue, NoticeLevel,
    SessionEventKind, SessionState,
};
use serde_json::{Value, json};

use super::Created;
use super::actor::Actor;

/// Client capabilities announced on attach. `chunked_snapshot` is left out: the windowed snapshot (at most 512
/// messages) arrives inline in the attach response.
const ATTACH_CAPABILITIES: [&str; 4] =
    ["attach_snapshot", "event_sequence", "slim_attach", "windowed_snapshot"];
/// Attempts for an attach that Prime answers with `session_recovering` or `worker_overloaded`.
const ATTACH_ATTEMPTS: u32 = 5;
/// Id of the model control.
pub(super) const MODEL_CONTROL_ID: &str = "model";

/// How a session actor finds its Prime session.
#[derive(Debug)]
pub(crate) enum Opening {
    /// `create` just made it.
    Created(Created),
    /// Resume this stored binding: attach to its handle, else reopen its file.
    Resume(AgentBinding),
}

impl Actor {
    /// Finds and attaches the Prime session, then reports `Idle` unless it is working. `Err` is the reason the
    /// session fails.
    pub(super) async fn open(&mut self, opening: Opening) -> Result<(), String> {
        match opening {
            Opening::Created(created) => {
                self.map = MapState::new(&created.session_id);
                self.handle = created.handle;
                self.session_file = created.session_file;
                self.attach(true).await.map_err(|e| format!("cannot attach to the Prime session: {e}"))?;
            }
            Opening::Resume(bound) => {
                let how = self.resume(bound).await?;
                self.notice(NoticeLevel::Info, how.to_owned()).await;
            }
        }
        if !self.state.is_busy() {
            self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await;
        }
        Ok(())
    }

    /// The resume steps: attach to the bound worker; if it is gone, reopen the saved file; if another worker
    /// already holds that file, attach there. Returns the notice text.
    async fn resume(&mut self, bound: AgentBinding) -> Result<&'static str, String> {
        self.map =
            MapState::from_cursor(&bound.agent_session_id, bound.cursor.as_deref().unwrap_or_default());
        self.session_file.clone_from(&bound.resume_path);
        if let Some(handle) = bound.handle.clone() {
            self.handle = handle;
            match self.attach(false).await {
                Ok(()) => return Ok("Re-attached to the running Prime session"),
                Err(error) if super::commands::is_lost(&error) => return Err(error.to_string()),
                Err(error) => {
                    tracing::debug!(%error, "the bound Prime worker is gone; reopening the session file");
                }
            }
        }
        let Some(path) = bound.resume_path else {
            return Err("the Prime session is gone and has no saved file to reopen".to_owned());
        };
        match super::create(&self.client, &self.core.config, &self.launch, Some(path)).await {
            Ok(created) => {
                self.handle = created.handle;
                self.session_file = created.session_file.or(self.session_file.take());
            }
            Err(ClientError::Rejected { info: Some(info), .. })
                if info.kind() == ErrorCode::SessionAlreadyActive && info.active_session_id.is_some() =>
            {
                self.handle = info.active_session_id.unwrap_or_default();
            }
            Err(error) => return Err(format!("cannot reopen the Prime session: {error}")),
        }
        self.attach(false).await.map_err(|e| format!("cannot attach to the Prime session: {e}"))?;
        Ok("Reopened the Prime session from its saved file")
    }

    /// Subscribes to the session's frames, then attaches; maps the snapshot and reads the extras. `fresh` is a
    /// session just created: no resume cursor, and an empty transcript is not replaced.
    pub(super) async fn attach(&mut self, fresh: bool) -> Result<(), ClientError> {
        self.drain_events().await;
        // Subscribe before attach: frames sent right after the attach response must land in this channel.
        self.frames = self.client.session_frames(&self.handle);
        self.frames_open = true;
        let resume_cursor = if fresh { None } else { resume_cursor(&self.map) };
        // Without a cursor the daemon has nothing to replay from, so the snapshot is the only history (an adopted
        // session, or one resumed from a binding that never saw an event).
        let no_cursor = resume_cursor.is_none();
        let command = AttachCommand {
            active_session_id: self.handle.clone(),
            client_id: None,
            capabilities: Some(ATTACH_CAPABILITIES.iter().map(|c| (*c).to_owned()).collect()),
            resume_cursor,
        };
        let mut attempt = 0;
        let data = loop {
            match self.client.request(Command::Attach(command.clone())).await {
                Ok(data) => break data,
                Err(ClientError::Rejected { info: Some(info), .. })
                    if matches!(info.kind(), ErrorCode::SessionRecovering | ErrorCode::WorkerOverloaded)
                        && attempt + 1 < ATTACH_ATTEMPTS =>
                {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(100 << attempt)).await;
                }
                Err(error) => return Err(error),
            }
        };
        let mut attached: AttachData = serde_json::from_value(data).unwrap_or_default();
        if no_cursor {
            "unavailable".clone_into(&mut attached.replay.status);
        }
        let snapshot = &attached.snapshot;
        self.floor = (snapshot.last_event_cursor.generation.clone(), snapshot.last_event_cursor.sequence);
        if let Some(file) =
            snapshot.summary.session_file.clone().or_else(|| snapshot.state.session_file.clone())
        {
            self.session_file = Some(file);
        }
        let current_model = snapshot.state.model.clone();
        let mut out = map_attach(&mut self.map, snapshot, &attached.replay);
        if fresh {
            out.retain(|e| !matches!(e, SessionEventKind::TranscriptReplaced { items } if items.is_empty()));
        }
        self.emit_all(out).await;
        self.extras(current_model.as_ref()).await;
        self.emit_binding().await;
        Ok(())
    }

    /// Folds the events still queued on the old channel before it is replaced, so a re-attach misses less.
    async fn drain_events(&mut self) {
        if !self.frames_open {
            return;
        }
        while let Ok(frame) = self.frames.try_recv() {
            if let SessionFrame::Event(event) = frame {
                self.event(*event).await;
            }
        }
    }

    /// Reads what the snapshot does not carry: the session's heartbeat, its sub-agents and the models.
    async fn extras(&mut self, current_model: Option<&Value>) {
        let sid = self.handle.clone();
        if self.caps.heartbeats {
            match self.client.request(Command::HeartbeatGet { active_session_id: sid.clone() }).await {
                Ok(data) => {
                    let job = super::admin::job(data.get("heartbeat").unwrap_or(&Value::Null));
                    self.emit_heartbeat(job).await;
                }
                Err(error) => tracing::debug!(%error, "heartbeat_get failed"),
            }
        }
        match self.client.request(Command::GetRlmChildren { active_session_id: sid.clone() }).await {
            Ok(data) => {
                let children = data.get("children").and_then(Value::as_array).cloned().unwrap_or_default();
                for child in children {
                    let out = map_event(&mut self.map, &EventWire::RlmChildUpdate(child));
                    self.emit_all(out).await;
                }
            }
            Err(error) => tracing::debug!(%error, "get_rlm_children failed"),
        }
        if self.caps.set_model {
            match self.client.request(Command::GetAvailableModels { active_session_id: sid }).await {
                Ok(data) => {
                    self.model = model_control(&data, current_model);
                    self.emit_controls().await;
                }
                Err(error) => tracing::debug!(%error, "get_available_models failed"),
            }
        }
    }

    /// The session's heartbeat, emitted when it changed.
    pub(super) async fn emit_heartbeat(&mut self, job: Option<dirigent_types::ScheduledJob>) {
        if self.last_heartbeat != job {
            self.last_heartbeat.clone_from(&job);
            self.emit(SessionEventKind::HeartbeatUpdated(job)).await;
        }
    }
}

/// The resume cursor of a mapping state, when it has seen any event.
fn resume_cursor(map: &MapState) -> Option<Value> {
    let repr: Value = serde_json::from_str(&map.cursor()).ok()?;
    let generation = repr.get("generation").and_then(Value::as_str).filter(|g| !g.is_empty())?;
    Some(json!({ "generation": generation, "sequence": repr.get("sequence").cloned().unwrap_or(json!(0)) }))
}

/// The model picker from `get_available_models`; `None` when the daemon offers no model. Values are
/// `<provider>/<model id>`.
pub(super) fn model_control(data: &Value, current: Option<&Value>) -> Option<ControlOption> {
    let models = data.get("models").and_then(Value::as_array)?;
    let text = |m: &Value, key: &str| m.get(key).and_then(Value::as_str).map(str::to_owned);
    let choices: Vec<ControlChoice> = models
        .iter()
        .filter_map(|m| {
            let provider = text(m, "provider")?;
            let id = text(m, "id").or_else(|| text(m, "modelId"))?;
            let name = text(m, "name").unwrap_or_else(|| id.clone());
            Some(ControlChoice {
                value: format!("{provider}/{id}"),
                name,
                description: None,
                group: Some(provider),
            })
        })
        .collect();
    let first = choices.first()?.value.clone();
    let value = current.and_then(model_value).unwrap_or(first);
    Some(ControlOption {
        id: MODEL_CONTROL_ID.to_owned(),
        name: "Model".to_owned(),
        description: None,
        kind: ControlKind::Model,
        source: ControlSource::Native,
        value: ControlValue::Select(value),
        choices,
    })
}

/// `<provider>/<id>` of a model as the connection state reports it: an object or a plain string.
fn model_value(model: &Value) -> Option<String> {
    if let Some(text) = model.as_str() {
        return Some(text.to_owned());
    }
    let provider = model.get("provider").and_then(Value::as_str)?;
    let id = model.get("id").or_else(|| model.get("modelId")).and_then(Value::as_str)?;
    Some(format!("{provider}/{id}"))
}
