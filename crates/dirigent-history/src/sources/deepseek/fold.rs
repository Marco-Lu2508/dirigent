// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds `DeepSeek` log records into a summary and a transcript in one pass. Ported from Codeg's `deepseek.rs`
//! (usage at lines 783-822, events at 823-1318, assistant assembly at 1319-1418), reduced to what Dirigent's
//! transcript model shows. Not ported: sub-agent sessions (`delegationDepth > 0`), image bytes from the
//! attachment store (an image prompt shows as `[image]`), per-step edit diffs, and the compaction summary text.

use std::collections::HashMap;

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, StopReason, ToolCall, ToolCallId, ToolCallStatus,
    ToolCallUpdate, ToolContent, ToolKind, ToolLocation, Transcript, TranscriptItem,
};
use serde_json::Value;

use crate::meta::{TokenUsage, push_unique_model};
use crate::text::{TOOL_OUTPUT_MAX_CHARS, title_from_text, truncate_chars};
use crate::timestamp::value_ms;

/// The summary and transcript of one finished pass.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    pub(super) cwd: Option<String>,
    pub(super) title: Option<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) models: Vec<String>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
    /// A sub-agent session (`delegationDepth > 0`): read, but not a conversation the user started.
    pub(super) delegated: bool,
}

/// One pass over a `DeepSeek` log. With `collect == false` only the summary is built.
#[derive(Debug)]
pub(super) struct Folder {
    collect: bool,
    out: Finished,
    session_title: Option<String>,
    prompt_title: Option<String>,
    /// Text runs emitted per response id, so each run gets its own `<response-id>#<n>` message.
    text_runs: HashMap<String, u32>,
    /// Largest usage payload per response id: a response is billed once, however many records repeat it.
    usage_by_response: HashMap<String, TokenUsage>,
}

impl Folder {
    pub(super) fn new(collect: bool) -> Self {
        Self {
            collect,
            out: Finished::default(),
            session_title: None,
            prompt_title: None,
            text_runs: HashMap::new(),
            usage_by_response: HashMap::new(),
        }
    }

    /// Takes in one record `{type, seq, time, data}`. Unknown kinds are ignored.
    pub(super) fn feed(&mut self, record: &Value) {
        let seq = record.get("seq").and_then(Value::as_u64).unwrap_or(0);
        if let Some(ms) = record.get("time").and_then(value_ms) {
            self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
            self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
        }
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        if kind == "session" {
            self.out.delegated = record.get("delegationDepth").and_then(Value::as_u64).unwrap_or(0) > 0;
            if let Some(cwd) =
                record.get("cwd").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty())
            {
                self.out.cwd = Some(cwd.to_owned());
            }
            return;
        }
        let Some(data) = record.get("data") else { return };
        match kind {
            "request/header" => {
                if let Some(model) = data.pointer("/header/config/model").and_then(Value::as_str) {
                    push_unique_model(&mut self.out.models, model);
                }
            }
            "session/title" => {
                if let Some(title) =
                    data.get("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty())
                {
                    self.session_title = Some(title.to_owned());
                }
            }
            "user/message" => self.user(data, seq),
            "assistant/message" => self.assistant(data, seq),
            "tool/result" => self.tool_result(data),
            "turn/end" => self.turn_end(data),
            "compaction/end" if data.get("error").is_none_or(Value::is_null) => {
                self.emit(|| {
                    SessionEventKind::ItemAdded(TranscriptItem::Notice {
                        level: NoticeLevel::Info,
                        text: "Context compacted".to_owned(),
                    })
                });
            }
            _ => {}
        }
    }

    /// Ends the pass.
    pub(super) fn finish(mut self) -> Finished {
        for usage in self.usage_by_response.values() {
            self.out.usage.add(usage);
        }
        self.out.title = self.session_title.or(self.prompt_title);
        self.out
    }

    fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(&make());
        }
    }

    fn user(&mut self, data: &Value, seq: u64) {
        if data.pointer("/source/kind").and_then(Value::as_str) != Some("user") {
            return;
        }
        let text = text_parts(data.get("content"));
        if text.trim().is_empty() {
            return;
        }
        if self.prompt_title.is_none() {
            self.prompt_title = title_from_text(&text);
        }
        let id = match data.get("id").and_then(Value::as_str) {
            Some(id) => MessageId::new(id),
            None => MessageId::new(format!("user-{seq}")),
        };
        self.out.message_count += 1;
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
        });
    }

    fn assistant(&mut self, data: &Value, seq: u64) {
        let message = data.get("message");
        let response = message
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .map_or_else(|| format!("response-{seq}"), str::to_owned);
        if let Some(usage) = data.get("usage").and_then(usage_of) {
            let slot = self.usage_by_response.entry(response.clone()).or_default();
            if usage.total() > slot.total() {
                *slot = usage;
            }
        }
        let Some(blocks) = message.and_then(|m| m.get("content")).and_then(Value::as_array) else { return };
        // Reasoning fragments join directly, as one thought per response.
        let thought: String = blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("reasoning"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect();
        if !thought.trim().is_empty() {
            let id = MessageId::new(format!("{response}#thought"));
            self.emit(move || SessionEventKind::ThoughtChunk { id, text: thought });
        }
        // Adjacent text blocks form one run; a tool call ends the run.
        let mut run: Vec<&str> = Vec::new();
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) =
                        block.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty())
                    {
                        run.push(text);
                    }
                }
                Some("tool-call") => {
                    self.text_run(&response, &run);
                    run.clear();
                    self.tool_call(block);
                }
                _ => {}
            }
        }
        self.text_run(&response, &run);
    }

    /// Emits one agent message for a run of text blocks, with its own id.
    fn text_run(&mut self, response: &str, run: &[&str]) {
        if run.is_empty() {
            return;
        }
        let count = self.text_runs.entry(response.to_owned()).or_insert(0);
        let id = MessageId::new(format!("{response}#{count}"));
        *count += 1;
        let text = run.join("\n\n");
        self.out.message_count += 1;
        self.emit(move || SessionEventKind::AgentMessageChunk { id, text });
    }

    fn tool_call(&mut self, block: &Value) {
        let Some(id) = block.get("id").and_then(Value::as_str) else { return };
        let name = block.get("name").and_then(Value::as_str).unwrap_or("unknown");
        let raw_input = block.get("arguments").map(|args| match args.as_str() {
            Some(text) => serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned())),
            None => args.clone(),
        });
        let locations: Vec<ToolLocation> = raw_input
            .as_ref()
            .and_then(|input| input.get("file_path").or_else(|| input.get("path")))
            .and_then(Value::as_str)
            .into_iter()
            .map(|path| ToolLocation { path: path.to_owned(), line: None })
            .collect();
        let call = ToolCall {
            id: ToolCallId::new(id),
            title: title_of(name, raw_input.as_ref()),
            kind: kind_of(name),
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations,
            raw_input,
        };
        self.emit(move || SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
    }

    fn tool_result(&mut self, data: &Value) {
        // v3 wraps the result in a `tool-result` block; v4 puts `toolCallId` on the message itself. Read both.
        let message = data.get("message").unwrap_or(data);
        let wrapper = message.get("content").and_then(Value::as_array).and_then(|items| {
            items.iter().find(|i| i.get("type").and_then(Value::as_str) == Some("tool-result"))
        });
        let source = wrapper.unwrap_or(message);
        let Some(id) = source.get("toolCallId").and_then(Value::as_str) else { return };
        let failed = source.get("isError").and_then(Value::as_bool).unwrap_or(false);
        let text = truncate_chars(&text_parts(source.get("content")), TOOL_OUTPUT_MAX_CHARS);
        let update = ToolCallUpdate {
            id: ToolCallId::new(id),
            title: None,
            kind: None,
            status: Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed }),
            content: Some(vec![ToolContent::Text { text }]),
            locations: None,
            raw_input: None,
        };
        self.emit(move || SessionEventKind::ToolCallUpdated(update));
    }

    fn turn_end(&mut self, data: &Value) {
        let Some(kind) = data.pointer("/reason/kind").and_then(Value::as_str) else { return };
        let stop_reason = match kind {
            "completed" => StopReason::EndTurn,
            "aborted" => StopReason::Cancelled,
            other => StopReason::Other(other.to_owned()),
        };
        self.emit(move || SessionEventKind::TurnEnded { stop_reason });
    }
}

/// Text of a message's content: a string, or the text blocks joined by a blank line; images show as `[image]`.
fn text_parts(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| match block.get("type").and_then(Value::as_str) {
                Some("text") => block.get("text").and_then(Value::as_str).map(str::to_owned),
                Some("image") => Some("[image]".to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

/// Token usage of one step. Reasoning tokens count as output. `None` when every counter is zero or absent.
fn usage_of(usage: &Value) -> Option<TokenUsage> {
    let field = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let parsed = TokenUsage {
        input_tokens: field("inputTokens"),
        output_tokens: field("outputTokens").saturating_add(field("reasoningTokens")),
        cache_read_tokens: field("cacheReadTokens"),
        cache_write_tokens: field("cacheWriteTokens"),
    };
    (parsed.total() > 0).then_some(parsed)
}

/// What kind of tool this is. `DeepSeek` names its tools in lower case.
fn kind_of(name: &str) -> ToolKind {
    match name {
        "read" => ToolKind::Read,
        "write" | "edit" => ToolKind::Edit,
        "bash" | "shell" | "exec" => ToolKind::Execute,
        "grep" | "glob" | "search" | "ls" => ToolKind::Search,
        "fetch" | "web_fetch" | "web_search" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// A one-line title: the tool name and its file or command argument.
fn title_of(name: &str, input: Option<&Value>) -> String {
    let arg = input.and_then(|input| {
        ["file_path", "path", "command", "pattern", "query"]
            .iter()
            .find_map(|key| input.get(*key).and_then(Value::as_str))
    });
    match arg {
        Some(arg) => truncate_chars(&format!("{name} {}", arg.lines().next().unwrap_or_default()), 80),
        None => name.to_owned(),
    }
}
