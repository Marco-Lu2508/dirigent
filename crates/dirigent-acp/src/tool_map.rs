//! Conversion of ACP tool calls, tool call updates and content into Dirigent types.

use agent_client_protocol::v1::schema::{
    ContentBlock, PermissionOption as AcpOption, PermissionOptionKind as AcpOptionKind,
    ToolCall as AcpToolCall, ToolCallContent, ToolCallLocation, ToolCallStatus as AcpStatus,
    ToolCallUpdate as AcpUpdate, ToolKind as AcpKind,
};
use dirigent_types::{
    PermissionOption, PermissionOptionKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolContent, ToolKind, ToolLocation,
};

/// Converts an ACP `tool_call` update into a Dirigent tool call.
pub(crate) fn tool_call(call: AcpToolCall) -> ToolCall {
    ToolCall {
        id: ToolCallId::new(call.tool_call_id.0.to_string()),
        title: call.title,
        kind: kind(call.kind),
        status: status(call.status),
        content: call.content.into_iter().filter_map(content).collect(),
        locations: call.locations.iter().map(location).collect(),
        raw_input: call.raw_input,
    }
}

/// Converts an ACP `tool_call_update` into a Dirigent update that carries only the fields present.
pub(crate) fn tool_call_update(update: AcpUpdate) -> ToolCallUpdate {
    let fields = update.fields;
    ToolCallUpdate {
        id: ToolCallId::new(update.tool_call_id.0.to_string()),
        title: fields.title,
        kind: fields.kind.map(kind),
        status: fields.status.map(status),
        content: fields.content.map(|items| items.into_iter().filter_map(content).collect()),
        locations: fields.locations.map(|items| items.iter().map(location).collect()),
        raw_input: fields.raw_input,
    }
}

/// Converts one permission option offered by the agent.
pub(crate) fn permission_option(option: &AcpOption) -> PermissionOption {
    PermissionOption {
        id: option.option_id.0.to_string(),
        name: option.name.clone(),
        kind: match option.kind {
            AcpOptionKind::AllowAlways => PermissionOptionKind::AllowAlways,
            AcpOptionKind::RejectOnce => PermissionOptionKind::RejectOnce,
            AcpOptionKind::RejectAlways => PermissionOptionKind::RejectAlways,
            _ => PermissionOptionKind::AllowOnce,
        },
    }
}

/// Maps a tool kind; kinds Dirigent does not know become `ToolKind::Other`.
fn kind(kind: AcpKind) -> ToolKind {
    match kind {
        AcpKind::Read => ToolKind::Read,
        AcpKind::Edit => ToolKind::Edit,
        AcpKind::Delete => ToolKind::Delete,
        AcpKind::Move => ToolKind::Move,
        AcpKind::Search => ToolKind::Search,
        AcpKind::Execute => ToolKind::Execute,
        AcpKind::Think => ToolKind::Think,
        AcpKind::Fetch => ToolKind::Fetch,
        AcpKind::SwitchMode => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    }
}

/// Maps a tool call status.
fn status(status: AcpStatus) -> ToolCallStatus {
    match status {
        AcpStatus::InProgress => ToolCallStatus::InProgress,
        AcpStatus::Completed => ToolCallStatus::Completed,
        AcpStatus::Failed => ToolCallStatus::Failed,
        _ => ToolCallStatus::Pending,
    }
}

/// Maps one content item. Text, diff and terminal content are kept; other blocks are logged and dropped.
fn content(item: ToolCallContent) -> Option<ToolContent> {
    match item {
        ToolCallContent::Content(content) => match content.content {
            ContentBlock::Text(text) => Some(ToolContent::Text { text: text.text }),
            other => {
                tracing::debug!(block = ?other, "ignoring non-text tool content in P0");
                None
            }
        },
        ToolCallContent::Diff(diff) => Some(ToolContent::Diff {
            path: diff.path.to_string_lossy().into_owned(),
            old_text: diff.old_text,
            new_text: diff.new_text,
        }),
        ToolCallContent::Terminal(terminal) => {
            Some(ToolContent::Terminal { terminal_id: terminal.terminal_id.0.to_string() })
        }
        other => {
            tracing::debug!(content = ?other, "ignoring unknown tool content");
            None
        }
    }
}

fn location(loc: &ToolCallLocation) -> ToolLocation {
    ToolLocation { path: loc.path.to_string_lossy().into_owned(), line: loc.line }
}
