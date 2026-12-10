//! Executes the scripted steps of one prompt turn and streams the results to the client.

use std::time::Duration;

use agent_client_protocol::v1::schema::{
    ContentBlock, ContentChunk, MessageId, Plan, PlanEntry, SessionId, SessionNotification, SessionUpdate,
    StopReason, TextContent, ToolCall, ToolCallUpdate, ToolCallUpdateFields,
};
use agent_client_protocol::{Client, ConnectionTo, Error};
use tokio::sync::watch;

use crate::scenario::{PromptEntry, Step};
use crate::steps::{self, Vars};

/// Placeholder in a `message` step that is replaced with the prompt text (used by the echo scenario).
pub const PROMPT_PLACEHOLDER: &str = "{prompt}";

/// What a step asks the turn loop to do next.
pub enum Flow {
    /// Continue with the next step.
    Continue,
    /// End the turn now with this stop reason.
    Stop(StopReason),
}

/// Everything a running turn needs: the connection, the session and its cancel signal.
pub struct Turn {
    /// Connection used to send notifications and requests to the client.
    pub cx: ConnectionTo<Client>,
    /// Session the turn belongs to.
    pub session_id: SessionId,
    /// Delay between streamed message chunks.
    pub chunk_delay: Duration,
    /// Becomes `true` when the client cancels the turn.
    pub cancel: watch::Receiver<bool>,
    /// Counter used to give each streamed message and thought a distinct id.
    pub next_message: u64,
    /// Whether the client advertised `clientCapabilities.elicitation.form` at `initialize`.
    pub form_supported: bool,
    /// Whether the client advertised `session.compaction` at `initialize`.
    pub compaction_supported: bool,
    /// Placeholder values for `{blocks}`, `{session}`, `{resumed}` and `{cwd}`.
    pub vars: Vars,
    /// Suffix appended to every agent message (`echo_state_in_reply`), if any.
    pub echo: Option<String>,
}

impl Turn {
    /// Returns `true` once the client has cancelled this turn.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    /// Sends a session update notification to the client.
    ///
    /// # Errors
    /// Returns an error if the connection is closed.
    pub fn notify(&self, update: SessionUpdate) -> Result<(), Error> {
        self.cx.send_notification(SessionNotification::new(self.session_id.clone(), update))
    }

    /// Runs the steps of a matched prompt entry and returns the stop reason of the turn.
    ///
    /// # Errors
    /// Returns an error if the connection to the client fails.
    pub async fn run_entry(&mut self, entry: &PromptEntry, prompt: &str) -> Result<StopReason, Error> {
        for step in &entry.steps {
            if self.is_cancelled() {
                return Ok(StopReason::Cancelled);
            }
            if let Flow::Stop(reason) = self.run_step(step, prompt).await? {
                return Ok(reason);
            }
        }
        Ok(StopReason::EndTurn)
    }

    /// Executes one step.
    async fn run_step(&mut self, step: &Step, prompt: &str) -> Result<Flow, Error> {
        match step {
            Step::Message(text) => {
                let text = self.vars.apply(&text.replace(PROMPT_PLACEHOLDER, prompt));
                self.stream_text(&text, Stream::Message).await?;
            }
            Step::Thought(text) => self.stream_text(text, Stream::Thought).await?,
            Step::ToolCall(spec) => {
                let call =
                    ToolCall::new(spec.id.clone(), spec.title.clone()).kind(spec.kind).status(spec.status);
                self.notify(SessionUpdate::ToolCall(call))?;
            }
            Step::ToolUpdate(spec) => {
                let fields = steps::tool_update_fields(spec);
                self.notify(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(spec.id.clone(), fields)))?;
            }
            Step::Plan(entries) => {
                let entries = entries
                    .iter()
                    .map(|e| PlanEntry::new(e.content.clone(), e.priority.clone(), e.status.clone()))
                    .collect();
                self.notify(SessionUpdate::Plan(Plan::new(entries)))?;
            }
            Step::Permission(spec) => return steps::permission(self, spec).await,
            Step::ReadFile(path) => steps::read_file(self, path).await?,
            Step::WriteFile(spec) => steps::write_file(self, spec).await?,
            Step::SubagentMessage(spec) => steps::subagent_message(self, spec)?,
            Step::SleepMs(ms) => {
                if self.sleep_or_cancel(Duration::from_millis(*ms)).await {
                    return Ok(Flow::Stop(StopReason::Cancelled));
                }
            }
            Step::Crash(code) => {
                eprintln!("fake agent crashing with code {code}");
                std::process::exit(*code)
            }
            Step::End(reason) => return Ok(Flow::Stop(*reason)),
            Step::Fail(message) => return Err(Error::internal_error().data(serde_json::json!(message))),
            Step::Update(update) => self.notify((**update).clone())?,
            Step::Elicitation(spec) => {
                if self.form_supported {
                    return steps::elicitation_form(self, spec).await;
                }
                return steps::permission(self, &spec.fallback).await;
            }
            Step::Usage(spec) => self.notify(steps::usage_update(spec))?,
            Step::Commands(commands) => self.notify(steps::commands_update(commands))?,
            Step::Compaction(spec) => {
                if self.compaction_supported {
                    steps::compaction(self, spec)?;
                }
            }
            Step::Title(title) => self.notify(steps::title_update(title))?,
            Step::UserChunk(text) => {
                let chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(text.clone())));
                self.notify(SessionUpdate::UserMessageChunk(chunk))?;
            }
        }
        Ok(Flow::Continue)
    }

    /// Streams `text` as message or thought chunks split after spaces, one message id per call.
    pub async fn stream_text(&mut self, text: &str, kind: Stream) -> Result<(), Error> {
        let suffixed;
        let text = match (kind, &self.echo) {
            (Stream::Message, Some(suffix)) => {
                suffixed = format!("{text}{suffix}");
                suffixed.as_str()
            }
            _ => text,
        };
        self.next_message += 1;
        let id = MessageId::new(format!("msg-{}", self.next_message));
        let chunks: Vec<&str> = text.split_inclusive(' ').collect();
        for (index, piece) in chunks.iter().enumerate() {
            let chunk =
                ContentChunk::new(ContentBlock::Text(TextContent::new(*piece))).message_id(Some(id.clone()));
            let update = match kind {
                Stream::Message => SessionUpdate::AgentMessageChunk(chunk),
                Stream::Thought => SessionUpdate::AgentThoughtChunk(chunk),
            };
            self.notify(update)?;
            if index + 1 < chunks.len() {
                tokio::time::sleep(self.chunk_delay).await;
            }
        }
        Ok(())
    }

    /// Sleeps for `dur`; returns `true` early if the turn is cancelled meanwhile.
    pub async fn sleep_or_cancel(&mut self, dur: Duration) -> bool {
        if self.is_cancelled() {
            return true;
        }
        tokio::select! {
            () = tokio::time::sleep(dur) => false,
            () = wait_for_cancel(&mut self.cancel) => true,
        }
    }
}

/// Which kind of text a streamed step produces.
#[derive(Clone, Copy)]
pub enum Stream {
    /// Agent message text.
    Message,
    /// Agent thought text.
    Thought,
}

/// Resolves once `cancel` holds `true`. Never resolves if the sender is gone without cancelling.
pub async fn wait_for_cancel(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Builds an empty tool call update that only names the call (used for permission requests).
#[must_use]
pub fn bare_tool_update(id: &str) -> ToolCallUpdate {
    ToolCallUpdate::new(id.to_owned(), ToolCallUpdateFields::new())
}
