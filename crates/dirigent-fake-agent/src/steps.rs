//! Step helpers that need client round trips: permission requests, file reads and tool update fields.

use std::path::Path;

use agent_client_protocol::Error;
use agent_client_protocol::v1::schema::{
    Content, ContentBlock, Diff, PermissionOption, PermissionOptionKind, ReadTextFileRequest,
    RequestPermissionOutcome, RequestPermissionRequest, TextContent, ToolCallContent, ToolCallUpdateFields,
};

use crate::runner::{Flow, Stream, Turn, bare_tool_update, wait_for_cancel};
use crate::scenario::{PermissionSpec, ToolUpdateSpec};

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

/// Asks the client to read `path` and streams the content (or the error) as a message.
///
/// # Errors
/// Returns an error only if the connection to the client fails.
pub async fn read_file(turn: &mut Turn, path: &Path) -> Result<(), Error> {
    let request = ReadTextFileRequest::new(turn.session_id.clone(), path.to_path_buf());
    let text = match turn.cx.send_request(request).block_task().await {
        Ok(response) => response.content,
        Err(error) => format!("read error: {error}"),
    };
    turn.stream_text(&text, Stream::Message).await
}
