//! Step helpers that need client round trips: permission requests, file reads and tool update fields.

use std::path::Path;

use agent_client_protocol::Error;
use agent_client_protocol::v1::schema::{
    Content, ContentBlock, ContentChunk, CreateElicitationRequest, Diff, Meta, PermissionOption,
    PermissionOptionKind, ReadTextFileRequest, RequestPermissionOutcome, RequestPermissionRequest,
    SessionUpdate, TextContent, ToolCallContent, ToolCallUpdateFields, WriteTextFileRequest,
};
use serde_json::json;

use crate::runner::{Flow, Stream, Turn, bare_tool_update, wait_for_cancel};
use crate::scenario::{
    CommandSpec, CompactionSpec, CompactionState, ElicitationSpec, PermissionSpec, SubagentDirection,
    SubagentMessageSpec, ToolUpdateSpec, UsageSpec, WriteFileSpec,
};

/// Builds a `usage_update` from scripted numbers; the cost key is left out when the scenario has no cost.
#[must_use]
pub fn usage_update(spec: &UsageSpec) -> agent_client_protocol::v1::schema::SessionUpdate {
    use agent_client_protocol::v1::schema::{Cost, SessionUpdate, UsageUpdate};
    let mut update = UsageUpdate::new(spec.used, spec.size);
    if let Some(cost) = &spec.cost {
        update = update.cost(Cost::new(cost.amount, cost.currency.clone()));
    }
    SessionUpdate::UsageUpdate(update)
}

/// Builds an `available_commands_update` from scripted commands.
#[must_use]
pub fn commands_update(commands: &[CommandSpec]) -> agent_client_protocol::v1::schema::SessionUpdate {
    use agent_client_protocol::v1::schema::{
        AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate, SessionUpdate,
        UnstructuredCommandInput,
    };
    let list = commands
        .iter()
        .map(|c| {
            let mut command = AvailableCommand::new(c.name.clone(), c.description.clone());
            if let Some(hint) = &c.input_hint {
                command = command
                    .input(AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(hint.clone())));
            }
            command
        })
        .collect();
    SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(list))
}

/// Builds a `session_info_update` that sets the session title.
#[must_use]
pub fn title_update(title: &str) -> agent_client_protocol::v1::schema::SessionUpdate {
    use agent_client_protocol::v1::schema::{SessionInfoUpdate, SessionUpdate};
    SessionUpdate::SessionInfoUpdate(SessionInfoUpdate::new().title(title.to_owned()))
}

/// Sends the `compaction_update` frames of one compaction step, in order.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub fn compaction(turn: &Turn, spec: &CompactionSpec) -> Result<(), Error> {
    use agent_client_protocol::v1::schema::{
        CompactionStatus, CompactionUpdate, ContentBlock, SessionUpdate, TextContent,
    };
    let status = match spec.status {
        CompactionState::InProgress => CompactionStatus::InProgress,
        CompactionState::Completed => CompactionStatus::Completed,
        CompactionState::Failed => CompactionStatus::Failed,
    };
    let mut update = CompactionUpdate::new(spec.id.clone(), status);
    if let Some(summary) = &spec.summary {
        update = update.summary(vec![ContentBlock::Text(TextContent::new(summary.clone()))]);
    }
    turn.notify(SessionUpdate::CompactionUpdate(update))
}

/// Builds the field changes of a `tool_update` step.
#[must_use]
pub fn tool_update_fields(spec: &ToolUpdateSpec) -> ToolCallUpdateFields {
    let mut content: Vec<ToolCallContent> = Vec::new();
    if let Some(text) = &spec.text {
        content
            .push(ToolCallContent::Content(Content::new(ContentBlock::Text(TextContent::new(text.clone())))));
    }
    if let Some(diff) = &spec.diff {
        content.push(ToolCallContent::Diff(
            Diff::new(diff.path.clone(), diff.new_text.clone()).old_text(diff.old_text.clone()),
        ));
    }
    let mut fields = ToolCallUpdateFields::new().status(spec.status);
    if !content.is_empty() {
        fields = fields.content(content);
    }
    fields
}

/// Sends a permission request and waits for the answer or a cancel.
///
/// Returns `Flow::Stop` for a cancelled request, or for a reject with `on_reject` set.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub async fn permission(turn: &mut Turn, spec: &PermissionSpec) -> Result<Flow, Error> {
    let options: Vec<PermissionOption> =
        spec.options.iter().map(|o| PermissionOption::new(o.id.clone(), o.name.clone(), o.kind)).collect();
    let mut tool_call = bare_tool_update(&spec.tool_call_id);
    tool_call.fields.title = Some(spec.title.clone());
    let request = RequestPermissionRequest::new(turn.session_id.clone(), tool_call, options);
    let pending = turn.cx.send_request(request).block_task();
    let mut cancel = turn.cancel.clone();

    let response = tokio::select! {
        response = pending => response?,
        () = wait_for_cancel(&mut cancel) => return Ok(Flow::Stop(
            agent_client_protocol::v1::schema::StopReason::Cancelled,
        )),
    };

    let selected = match response.outcome {
        RequestPermissionOutcome::Cancelled => {
            return Ok(Flow::Stop(agent_client_protocol::v1::schema::StopReason::Cancelled));
        }
        RequestPermissionOutcome::Selected(selected) => selected.option_id,
        _ => return Ok(Flow::Continue),
    };

    let rejected = spec.options.iter().find(|o| o.id == selected.to_string()).is_some_and(|o| {
        matches!(o.kind, PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways)
    });
    match (rejected, &spec.on_reject) {
        (true, Some(reason)) => Ok(Flow::Stop(*reason)),
        _ => Ok(Flow::Continue),
    }
}

/// Asks the client a form question with `elicitation/create` and waits for its answer.
///
/// The question is built from JSON so the wire shape matches Hermes exactly. An `accept` answer continues the
/// turn; `decline` and `cancel` are reported as answers too and never end the turn.
///
/// # Errors
/// Returns an error if the request cannot be built or the connection to the client fails.
pub async fn elicitation_form(turn: &mut Turn, spec: &ElicitationSpec) -> Result<Flow, Error> {
    let schema = if spec.choices.is_empty() {
        json!({"type": "string"})
    } else {
        json!({"type": "string", "enum": spec.choices})
    };
    let request_json = json!({
        "mode": "form",
        "sessionId": turn.session_id.to_string(),
        "message": spec.message,
        "requestedSchema": {
            "type": "object",
            "properties": {"answer": schema},
            "required": ["answer"]
        }
    });
    let request: CreateElicitationRequest = serde_json::from_value(request_json)
        .map_err(|error| Error::internal_error().data(json!(error.to_string())))?;
    let _answer = turn.cx.send_request(request).block_task().await?;
    Ok(Flow::Continue)
}

/// Asks the client to read `path` and streams the content (or the error) as a message.
///
/// # Errors
/// Returns an error only if the connection to the client fails.
pub async fn read_file(turn: &mut Turn, path: &Path) -> Result<(), Error> {
    let path = cwd_path(turn, path);
    let request = ReadTextFileRequest::new(turn.session_id.clone(), path);
    let text = match turn.cx.send_request(request).block_task().await {
        Ok(response) => response.content,
        Err(error) => format!("read error: {error}"),
    };
    turn.stream_text(&text, Stream::Message).await
}

/// Resolves a `{cwd}` placeholder at the start of a scripted file path.
fn cwd_path(turn: &Turn, path: &Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("{cwd}") {
        let mut resolved = std::path::PathBuf::from(&turn.vars.cwd);
        resolved.push(rest.trim_start_matches('/'));
        resolved
    } else {
        path.to_path_buf()
    }
}

/// Asks the client to write `spec.path` with `spec.content` and streams the outcome as a message.
///
/// # Errors
/// Returns an error only if the connection to the client fails.
pub async fn write_file(turn: &mut Turn, spec: &WriteFileSpec) -> Result<(), Error> {
    write_file_at(turn, &spec.path, &spec.content).await
}

/// Sends one `fs/write_text_file` request and streams the outcome as a message.
async fn write_file_at(turn: &mut Turn, path: &Path, content: &str) -> Result<(), Error> {
    let request =
        WriteTextFileRequest::new(turn.session_id.clone(), cwd_path(turn, path), content.to_owned());
    let text = match turn.cx.send_request(request).block_task().await {
        Ok(_) => "written".to_owned(),
        Err(error) => format!("write error: {error}"),
    };
    turn.stream_text(&text, Stream::Message).await
}

/// Sends a `subagent_message` update and continues the turn.
///
/// The update rides the ACP `_meta.dirigent` extension on an agent message chunk:
/// `{subagentId, direction: "to_subagent"|"from_subagent", text}`.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub fn subagent_message(turn: &mut Turn, spec: &SubagentMessageSpec) -> Result<(), Error> {
    let direction = match spec.direction {
        SubagentDirection::ToSubagent => "to_subagent",
        SubagentDirection::FromSubagent => "from_subagent",
    };
    let meta_value = serde_json::json!({
        "dirigent": {
            "kind": "subagent_message",
            "subagentId": spec.subagent_id,
            "direction": direction,
            "text": spec.text,
        }
    });
    let meta: Meta = serde_json::from_value(meta_value)
        .map_err(|error| Error::internal_error().data(json!(error.to_string())))?;
    let mut chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(spec.text.clone())));
    chunk.meta = Some(meta);
    let update = SessionUpdate::AgentMessageChunk(chunk);
    turn.notify(update)
}

/// Values substituted into a message step for one turn.
#[derive(Debug, Clone, Default)]
pub struct Vars {
    /// Comma list describing the prompt blocks, for example `text,image:image/png:8,resource:text/plain`.
    pub blocks: String,
    /// Session id of the turn.
    pub session: String,
    /// How the session started: `new`, `resume:<id>` or `load:<id>`.
    pub resumed: String,
    /// Working directory the session was created with.
    pub cwd: String,
}

impl Vars {
    /// Replaces every known placeholder in `text`.
    #[must_use]
    pub fn apply(&self, text: &str) -> String {
        text.replace("{blocks}", &self.blocks)
            .replace("{session}", &self.session)
            .replace("{resumed}", &self.resumed)
            .replace("{cwd}", &self.cwd)
    }
}

/// Describes each prompt block as `text`, `image:<mime>:<base64 length>`, `resource:<mime>` or `link`.
#[must_use]
pub fn describe_blocks(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .map(|block| match block {
            ContentBlock::Text(_) => "text".to_owned(),
            ContentBlock::Image(image) => format!("image:{}:{}", image.mime_type, image.data.len()),
            ContentBlock::Resource(resource) => {
                let mime = match &resource.resource {
                    agent_client_protocol::v1::schema::EmbeddedResourceResource::TextResourceContents(t) => {
                        t.mime_type.clone().unwrap_or_default()
                    }
                    agent_client_protocol::v1::schema::EmbeddedResourceResource::BlobResourceContents(b) => {
                        b.mime_type.clone().unwrap_or_default()
                    }
                    _ => String::new(),
                };
                format!("resource:{mime}")
            }
            ContentBlock::ResourceLink(_) => "link".to_owned(),
            _ => "other".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(",")
}
