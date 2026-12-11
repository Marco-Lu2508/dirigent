//! Session commands: prompts, steering, cancel and close, controls, sub-agents, compaction, extensions, export.

use std::fmt::Write as _;
use std::ops::ControlFlow;

use dirigent_prime::map::{REASONING_CONTROL_ID, own_prompt, refine_started, subagent_removed};
use dirigent_prime::wire::Command;
use dirigent_prime::wire::command::PromptCommand;
use dirigent_prime::wire::payload::ErrorCode;
use dirigent_prime::{ClientError, PrimeClient};
use dirigent_types::{
    AttachmentKind, ControlValue, ExportFormat, ExtensionCommand, ExtensionResult, PromptInput,
    SessionEventKind, SteerMode, SubagentAction, TranscriptItem,
};
use serde_json::Value;

use super::actor::Actor;
use super::attach::MODEL_CONTROL_ID;
use crate::{DriverError, Reply, SessionCommand};

impl Actor {
    /// Serves one command. `Break` ends the session.
    pub(super) async fn command(&mut self, command: SessionCommand) -> ControlFlow<()> {
        match command {
            SessionCommand::Prompt { text, accepted } => {
                let result = self.prompt(PromptInput::text(text)).await;
                let _ = accepted.send(result);
            }
            SessionCommand::PromptWith { input, accepted } => {
                let result = self.prompt(input).await;
                let _ = accepted.send(result);
            }
            SessionCommand::Steer { input, reply } => {
                let result = self.steer(&input).await;
                let _ = reply.send(result);
            }
            SessionCommand::Cancel { reply } => {
                let result = self.cancel().await;
                let _ = reply.send(result);
            }
            SessionCommand::Close => {
                let kill = Command::Kill { active_session_id: self.handle.clone() };
                if let Err(error) = self.client.request(kill).await {
                    tracing::warn!(%error, "Prime did not confirm the kill; the session file stays resumable");
                }
                self.closed().await;
                return ControlFlow::Break(());
            }
            SessionCommand::AnswerPermission { request_id, reply, .. } => {
                // Prime has no permission requests, so every answer names an unknown request: say so
                // instead of silently dropping the answer the UI believes landed.
                let _ = reply.send(Err(DriverError::UnknownPermission(request_id.to_string())));
            }
            SessionCommand::SetControl { control_id, value, reply } => {
                let result = self.set_control(&control_id, value).await;
                let _ = reply.send(result);
            }
            SessionCommand::Subagent { subagent_id, action, reply } => {
                let result = self.subagent(&subagent_id, action).await;
                let _ = reply.send(result);
            }
            SessionCommand::Compact { instructions, reply } => {
                let command = Command::Compact {
                    active_session_id: self.handle.clone(),
                    custom_instructions: instructions,
                };
                // Prime answers `compact` only when the summary is done; the actor keeps serving meanwhile.
                spawn_request(self.client.clone(), command, "compaction", reply);
            }
            SessionCommand::Extension { command, reply } => {
                let result = self.extension(command).await;
                let _ = reply.send(result);
            }
            SessionCommand::Export { format, reply } => self.export(format, reply),
            other @ (SessionCommand::AnswerQuestion { .. }
            | SessionCommand::AskDialog { .. }
            | SessionCommand::Healthcheck { .. }) => {
                let what = other.name();
                other.refuse(DriverError::Unsupported(what.to_owned()));
            }
        }
        ControlFlow::Continue(())
    }

    async fn prompt(&mut self, input: PromptInput) -> Result<(), DriverError> {
        if self.state.is_busy() {
            return Err(DriverError::Busy);
        }
        let message = prompt_text(&input)?;
        self.send_prompt(&message).await.map_err(|error| match error {
            ClientError::Rejected { error, .. } => DriverError::Protocol(error),
            other => client_error(other, "prompts"),
        })?;
        let mut out = own_prompt(&mut self.map, &message);
        if let Some(SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, attachments, .. })) =
            out.first_mut()
        {
            text.clone_from(&input.text);
            *attachments = input.attachment_metas();
        }
        self.emit_all(out).await;
        Ok(())
    }

    /// Sends prompt text. Always `followUp`, so admission also works after an abort or a compaction.
    async fn send_prompt(&self, message: &str) -> Result<Value, ClientError> {
        let command = PromptCommand {
            active_session_id: self.handle.clone(),
            message: message.to_owned(),
            streaming_behavior: Some("followUp".to_owned()),
        };
        self.client.request(Command::Prompt(command)).await
    }

    async fn steer(&mut self, input: &PromptInput) -> Result<SteerMode, DriverError> {
        if !self.state.is_busy() {
            return Err(DriverError::NoActiveTurn);
        }
        let message = prompt_text(input)?;
        let command = Command::Steer {
            active_session_id: self.handle.clone(),
            message: message.clone(),
            require_busy: true,
        };
        let data = self.client.request(command).await.map_err(|e| client_error(e, "steering"))?;
        if data.get("queued").and_then(Value::as_bool) == Some(false) {
            return Err(DriverError::NoActiveTurn);
        }
        // The steered message is echoed back later; register it so the echo is not shown twice.
        let out: Vec<SessionEventKind> = own_prompt(&mut self.map, &message)
            .into_iter()
            .filter(|e| !matches!(e, SessionEventKind::StateChanged(_)))
            .collect();
        self.emit_all(out).await;
        Ok(SteerMode::Steered)
    }

    async fn cancel(&mut self) -> Result<(), DriverError> {
        let active_session_id = self.handle.clone();
        let command = if self.compacting {
            Command::AbortCompaction { active_session_id }
        } else if self.state.is_busy() {
            Command::Abort { active_session_id }
        } else {
            // Honest ack: nothing was cancelled because nothing is running.
            return Err(DriverError::NoActiveTurn);
        };
        self.client.request(command).await.map(|_| ()).map_err(|error| {
            tracing::warn!(%error, "Prime refused to cancel");
            DriverError::Protocol(error.to_string())
        })
    }

    async fn set_control(&mut self, control_id: &str, value: ControlValue) -> Result<(), DriverError> {
        let ControlValue::Select(value) = value else {
            return Err(DriverError::Rejected(format!("`{control_id}` takes a choice, not a toggle")));
        };
        let active_session_id = self.handle.clone();
        if control_id == REASONING_CONTROL_ID {
            let command = Command::SetThinkingLevel { active_session_id, level: value };
            self.client.request(command).await.map_err(|e| client_error(e, "reasoning levels"))?;
            // `thinking_level_changed` follows as an event and updates the control.
            return Ok(());
        }
        if control_id != MODEL_CONTROL_ID {
            return Err(DriverError::Rejected(format!("Prime has no control `{control_id}`")));
        }
        let Some((provider, model_id)) = value.split_once('/') else {
            return Err(DriverError::Rejected(format!("`{value}` is not of the form provider/model")));
        };
        let command = Command::SetModel {
            active_session_id,
            provider: provider.to_owned(),
            model_id: model_id.to_owned(),
        };
        self.client.request(command).await.map_err(|e| client_error(e, "model selection"))?;
        if let Some(model) = &mut self.model {
            model.value = ControlValue::Select(value);
            self.emit_controls().await;
        }
        Ok(())
    }

    async fn subagent(&mut self, id: &str, action: SubagentAction) -> Result<(), DriverError> {
        let active_session_id = self.handle.clone();
        let child_id = id.to_owned();
        match action {
            SubagentAction::Cancel => {
                let command = Command::CancelRlmChild { active_session_id, child_id };
                self.client.request(command).await.map_err(|e| client_error(e, "cancelling sub-agents"))?;
            }
            SubagentAction::Delete => {
                let command = Command::DeleteRlmSubagent { active_session_id, child_id };
                self.client.request(command).await.map_err(|e| client_error(e, "deleting sub-agents"))?;
                self.emit_all(vec![subagent_removed(id)]).await;
            }
            SubagentAction::Steer { .. } => {
                return Err(DriverError::Unsupported("steering sub-agents".to_owned()));
            }
        }
        Ok(())
    }

    async fn extension(&mut self, command: ExtensionCommand) -> Result<ExtensionResult, DriverError> {
        let active_session_id = self.handle.clone();
        match command {
            ExtensionCommand::Goal(goal) => self.slash(&super::admin::goal_text(&goal), "goals").await,
            ExtensionCommand::Autonomy(autonomy) => {
                self.slash(&super::admin::autonomy_text(&autonomy), "autonomy").await
            }
            ExtensionCommand::Refine { instructions } => {
                let command = Command::Refine { active_session_id, instructions, rollback_id: None };
                self.client.request(command).await.map_err(|e| client_error(e, "refinement"))?;
                self.emit_all(vec![refine_started()]).await;
                Ok(ExtensionResult::Done)
            }
            ExtensionCommand::Heartbeat(heartbeat) => {
                if !self.caps.heartbeats {
                    return Err(DriverError::Unsupported("heartbeats".to_owned()));
                }
                let get = matches!(heartbeat, dirigent_types::HeartbeatCommand::Get);
                let command = super::admin::heartbeat_command(active_session_id, heartbeat);
                let data = self.client.request(command).await.map_err(|e| client_error(e, "heartbeats"))?;
                let job = super::admin::job(data.get("heartbeat").unwrap_or(&Value::Null));
                self.emit_heartbeat(job.clone()).await;
                Ok(if get { ExtensionResult::Heartbeat(job) } else { ExtensionResult::Done })
            }
        }
    }

    /// A session slash command, sent as prompt text. Its effects arrive as events; it changes no state here.
    async fn slash(&self, text: &str, feature: &str) -> Result<ExtensionResult, DriverError> {
        self.send_prompt(text).await.map_err(|e| client_error(e, feature))?;
        Ok(ExtensionResult::Done)
    }

    /// Asks Prime to write the export to a private temporary file, then returns its bytes.
    fn export(&self, format: ExportFormat, reply: Reply<Vec<u8>>) {
        let client = self.client.clone();
        let active_session_id = self.handle.clone();
        tokio::spawn(async move {
            let _ = reply.send(export(&client, active_session_id, format).await);
        });
    }
}

async fn export(
    client: &PrimeClient,
    active_session_id: String,
    format: ExportFormat,
) -> Result<Vec<u8>, DriverError> {
    let (ext, html) = match format {
        ExportFormat::Html => ("html", true),
        ExportFormat::Jsonl => ("jsonl", false),
        // Markdown export is built by the server from the transcript (CX11), not by the agent.
        ExportFormat::Markdown => {
            return Err(DriverError::Unsupported("markdown export is not served by the agent driver".into()));
        }
    };
    let dir = tempfile_dir()?;
    let target = dir.join(format!("export.{ext}"));
    let output_path = Some(target.display().to_string());
    let command = if html {
        Command::ExportHtml { active_session_id, output_path }
    } else {
        Command::ExportJsonl { active_session_id, output_path }
    };
    let result = async {
        let data = client.request(command).await.map_err(|e| client_error(e, "export"))?;
        let written = data.get("path").and_then(Value::as_str).map_or_else(|| target.clone(), Into::into);
        tokio::fs::read(&written)
            .await
            .map_err(|e| DriverError::Protocol(format!("cannot read the export: {e}")))
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    result
}

/// A fresh owner-only directory for one export.
fn tempfile_dir() -> Result<std::path::PathBuf, DriverError> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = std::env::temp_dir().join(format!("dirigent-prime-export-{}", uuid::Uuid::new_v4().simple()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| DriverError::Spawn(format!("cannot create an export directory: {e}")))?;
    Ok(dir)
}

/// Runs a request off the actor and answers `reply` with its outcome.
fn spawn_request(client: PrimeClient, command: Command, feature: &'static str, reply: Reply<()>) {
    tokio::spawn(async move {
        let result = client.request(command).await.map(|_| ()).map_err(|e| client_error(e, feature));
        let _ = reply.send(result);
    });
}

/// The text Prime gets for a prompt: context first, then the text, then text attachments quoted. Images are not
/// sent: the daemon's prompt command carries text only.
fn prompt_text(input: &PromptInput) -> Result<String, DriverError> {
    let mut text = String::new();
    if let Some(context) = input.context.as_deref().filter(|c| !c.is_empty()) {
        text.push_str(context);
        text.push_str("\n\n");
    }
    text.push_str(&input.text);
    for attachment in &input.attachments {
        if attachment.meta.kind == AttachmentKind::Image {
            return Err(DriverError::Unsupported("image prompts".to_owned()));
        }
        let body = String::from_utf8_lossy(&attachment.data);
        let _ = write!(text, "\n\n{}:\n```\n{body}\n```", attachment.meta.name);
    }
    Ok(text)
}

/// Whether an error means the connection went away (the driver then waits for it instead of failing).
pub(super) fn is_lost(error: &ClientError) -> bool {
    matches!(error, ClientError::ConnectionLost | ClientError::Timeout | ClientError::Unreachable(_))
}

/// A request failure as a driver error. `feature` names what an unknown command means the daemon lacks.
pub(super) fn client_error(error: ClientError, feature: &str) -> DriverError {
    match error {
        ClientError::Rejected { error, info } => {
            if let Some(info) = info.filter(|i| i.kind() == ErrorCode::ModelProviderUnauthenticated) {
                return DriverError::AuthRequired { methods: Vec::new(), provider: info.provider };
            }
            if error.starts_with("Unknown daemon command") {
                DriverError::Unsupported(feature.to_owned())
            } else {
                DriverError::Rejected(error)
            }
        }
        ClientError::Busy => DriverError::Busy,
        ClientError::NotInstalled(path) => DriverError::NotFound(path.display().to_string()),
        ClientError::Incompatible(text) => DriverError::Protocol(text),
        other => DriverError::Exited(other.to_string()),
    }
}
