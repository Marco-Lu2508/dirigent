//! Scripted replies: a JSON file lists the models served and the replies handed out in request order.

use serde::Deserialize;
use thiserror::Error;

/// Errors from reading a script file.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ScriptError {
    /// The text is not JSON of the script shape.
    #[error("script is not valid: {0}")]
    Parse(String),
    /// No model names are listed, so every request would be rejected.
    #[error("script lists no models")]
    NoModels,
    /// No replies are listed, so the first request would find the script exhausted.
    #[error("script has no replies")]
    NoReplies,
    /// A reply has neither content nor tool calls.
    #[error("reply {index} has neither content nor tool_calls")]
    EmptyReply {
        /// Zero-based position of the reply in the script.
        index: usize,
    },
}

/// A complete script: the models served and the replies, consumed one per request.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Script {
    /// Model ids reported by `/v1/models` and accepted by `/v1/chat/completions`.
    pub models: Vec<String>,
    /// Replies handed out in order, one per chat completion request.
    pub replies: Vec<Reply>,
}

/// One scripted assistant turn.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Reply {
    /// Text content of the assistant message.
    #[serde(default)]
    pub content: Option<String>,
    /// Streaming pieces of `content`. Without them, `content` goes out as one piece.
    #[serde(default)]
    pub chunks: Option<Vec<String>>,
    /// Tool calls the assistant makes in this turn.
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    /// Which requests this reply answers; without it the reply answers the next request, in script order.
    #[serde(default)]
    pub when: Option<When>,
    /// Keep the reply available after it was used (for requests that repeat, such as session titles).
    #[serde(default)]
    pub repeat: bool,
}

/// Conditions on a chat completion request; every field that is set must hold.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct When {
    /// The text of the last `user` message contains this.
    #[serde(default)]
    pub user_contains: Option<String>,
    /// The request ends with the result of the tool call with this id.
    #[serde(default)]
    pub tool_result_for: Option<String>,
    /// The first (system) message contains this.
    #[serde(default)]
    pub system_contains: Option<String>,
}

/// What [`When`] looks at in one request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestView {
    /// Text of the last `user` message.
    pub last_user: String,
    /// Text of the first `system` message.
    pub system: String,
    /// Tool call id when the last message is a tool result.
    pub tool_result_for: Option<String>,
}

impl When {
    /// Whether `view` meets every condition.
    #[must_use]
    pub fn matches(&self, view: &RequestView) -> bool {
        self.user_contains.as_ref().is_none_or(|t| view.last_user.contains(t.as_str()))
            && self.system_contains.as_ref().is_none_or(|t| view.system.contains(t.as_str()))
            && self.tool_result_for.as_ref().is_none_or(|id| view.tool_result_for.as_deref() == Some(id))
    }
}

/// A scripted tool call.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ToolCall {
    /// Call id that the client must echo back in the tool result message.
    pub id: String,
    /// Name of the function the model calls.
    pub name: String,
    /// JSON arguments; sent on the wire as a JSON-encoded string.
    pub arguments: serde_json::Value,
}

impl Script {
    /// Parses and validates a script.
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError`] when the JSON does not match the shape or a list is empty.
    pub fn from_json(text: &str) -> Result<Self, ScriptError> {
        let script: Self = serde_json::from_str(text).map_err(|e| ScriptError::Parse(e.to_string()))?;
        script.validate()?;
        Ok(script)
    }

    fn validate(&self) -> Result<(), ScriptError> {
        if self.models.is_empty() {
            return Err(ScriptError::NoModels);
        }
        if self.replies.is_empty() {
            return Err(ScriptError::NoReplies);
        }
        for (index, reply) in self.replies.iter().enumerate() {
            let has_content = reply.content.as_deref().is_some_and(|c| !c.is_empty());
            if !has_content && reply.tool_calls.is_empty() {
                return Err(ScriptError::EmptyReply { index });
            }
        }
        Ok(())
    }
}

impl Reply {
    /// The streaming pieces of the text content, in order.
    ///
    /// Uses `chunks` when given, otherwise the whole `content` as one piece, otherwise nothing.
    #[must_use]
    pub fn stream_pieces(&self) -> Vec<String> {
        match (&self.chunks, &self.content) {
            (Some(chunks), _) => chunks.clone(),
            (None, Some(content)) if !content.is_empty() => vec![content.clone()],
            _ => Vec::new(),
        }
    }
}

/// Hands out the scripted replies in order.
#[derive(Debug)]
pub struct Cursor {
    script: Script,
    next: usize,
    used: Vec<bool>,
}

impl Cursor {
    /// Starts at the first reply.
    #[must_use]
    pub fn new(script: Script) -> Self {
        let used = vec![false; script.replies.len()];
        Self { script, next: 0, used }
    }

    /// The model ids the script serves.
    #[must_use]
    pub fn models(&self) -> &[String] {
        &self.script.models
    }

    /// Returns the next reply, or `None` once every reply has been used. Ignores conditions.
    pub fn take_next(&mut self) -> Option<Reply> {
        let reply = self.script.replies.get(self.next)?.clone();
        self.next += 1;
        Some(reply)
    }

    /// The reply for `view`: the first unused reply with a matching `when`, else the next unconditional reply in
    /// script order (a reply with `repeat` stays available). `None` when nothing is left.
    pub fn take_for(&mut self, view: &RequestView) -> Option<Reply> {
        let conditional = self
            .script
            .replies
            .iter()
            .enumerate()
            .find(|(i, r)| (r.repeat || !self.used[*i]) && r.when.as_ref().is_some_and(|w| w.matches(view)))
            .map(|(i, _)| i);
        let index = conditional.or_else(|| {
            (self.next..self.script.replies.len()).find(|i| self.script.replies[*i].when.is_none())
        })?;
        self.used[index] = true;
        if conditional.is_none() {
            self.next = index + 1;
        }
        Some(self.script.replies[index].clone())
    }
}
