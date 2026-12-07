//! The provider seam of the relay and the confirmation gate of the tool calls.

use std::collections::HashMap;

use async_trait::async_trait;
use serde_json::Value;

use super::session::{MAX_PENDING_CALLS, SessionParams};
use super::tools::Tool;
use crate::error::VoiceError;
use crate::remote::ApiKey;

/// What a provider sends back.
#[derive(Debug, Clone, PartialEq)]
pub enum ProviderEvent {
    /// Assistant speech, raw PCM16.
    Audio(Vec<u8>),
    /// A transcript line (`user` or `assistant`).
    Transcript {
        /// Who spoke.
        role: String,
        /// The text.
        text: String,
    },
    /// The model asks for a tool.
    ToolCall {
        /// Identifies the call.
        call_id: String,
        /// The tool name as the model wrote it; unchecked.
        name: String,
        /// The arguments; unchecked.
        args: Value,
    },
    /// The provider ended the session.
    Closed,
}

/// The sending half of a provider connection.
#[async_trait]
pub trait ProviderTx: Send {
    /// Sends microphone audio (raw PCM16) to the provider.
    ///
    /// # Errors
    /// [`VoiceError`] when the connection is gone.
    async fn send_audio(&mut self, pcm: Vec<u8>) -> Result<(), VoiceError>;
    /// Sends the result of a tool call.
    ///
    /// # Errors
    /// [`VoiceError`] when the connection is gone.
    async fn send_tool_result(&mut self, call_id: &str, output: Value) -> Result<(), VoiceError>;
    /// Closes the connection. Never fails; a closed connection stays closed.
    async fn close(&mut self);
}

/// The receiving half of a provider connection.
#[async_trait]
pub trait ProviderRx: Send {
    /// The next event, or `None` when the connection ended. Cancel-safe: the relay selects on it.
    async fn next(&mut self) -> Option<ProviderEvent>;
}

/// Both halves of one provider connection.
pub struct ProviderLink {
    /// Sends to the provider.
    pub tx: Box<dyn ProviderTx>,
    /// Receives from the provider.
    pub rx: Box<dyn ProviderRx>,
}

/// Opens provider connections. The vendor's wire protocol lives behind this trait; the key is attached here and
/// nowhere else, so it never appears in a frame to the browser.
#[async_trait]
pub trait RealtimeProvider: Send + Sync {
    /// Connects with `key` for the checked `params`.
    ///
    /// # Errors
    /// [`VoiceError`] when the provider cannot be reached or refuses the key.
    async fn connect(&self, params: &SessionParams, key: &ApiKey) -> Result<ProviderLink, VoiceError>;
}

/// What the user's answer to a pending call means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Confirmed: run this tool now.
    Run(Tool),
    /// Refused: nothing runs.
    Refused,
    /// No pending call has this id (also a second answer to the same call).
    Unknown,
}

/// Tool calls that wait for the user's click. A call runs only through [`Confirmations::answer`] with `ok = true`.
#[derive(Debug, Default)]
pub struct Confirmations {
    pending: HashMap<String, Tool>,
}

impl Confirmations {
    /// An empty gate.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Holds `tool` until the user answers. `false` when the id is already pending or [`MAX_PENDING_CALLS`] wait.
    pub fn submit(&mut self, call_id: &str, tool: Tool) -> bool {
        if self.pending.len() >= MAX_PENDING_CALLS || self.pending.contains_key(call_id) {
            return false;
        }
        self.pending.insert(call_id.to_owned(), tool);
        true
    }

    /// Takes the answer of the user. Each call can be answered once.
    pub fn answer(&mut self, call_id: &str, ok: bool) -> Answer {
        match self.pending.remove(call_id) {
            None => Answer::Unknown,
            Some(tool) if ok => Answer::Run(tool),
            Some(_) => Answer::Refused,
        }
    }

    /// Number of calls waiting.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// True when no call waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}
