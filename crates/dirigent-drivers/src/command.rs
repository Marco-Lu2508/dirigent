//! Commands into a running session.

use dirigent_types::{
    ControlValue, ExportFormat, ExtensionCommand, ExtensionResult, PermissionRequestId, PromptInput,
    QuestionId, QuestionRequest, QuestionResolution, SteerMode, SubagentAction,
};
use tokio::sync::oneshot;

use crate::DriverError;

/// Where a command's outcome goes. Dropping it unanswered reads as [`DriverError::Closed`] on the other side.
pub type Reply<T> = oneshot::Sender<Result<T, DriverError>>;

/// Commands into a running session. A driver answers every command its agent lacks with
/// [`DriverError::Unsupported`] (through `reply` where there is one, else by ignoring it with a log line), so a
/// new variant never needs a new driver.
#[derive(Debug)]
pub enum SessionCommand {
    /// Start a turn. `accepted` resolves once the prompt was handed to the agent, or with
    /// [`DriverError::Busy`] if a turn is already running. The turn's end arrives as a `TurnEnded` event.
    Prompt {
        /// Prompt text.
        text: String,
        /// Acceptance signal.
        accepted: oneshot::Sender<Result<(), DriverError>>,
    },
    /// Cancel the running turn or compaction, if any. Pending permission requests and questions resolve as
    /// cancelled. The reply is `Ok` only when a turn (or compaction) was really cancelled; with none running it
    /// is [`DriverError::NoActiveTurn`], so an idle cancel is never reported as a success.
    Cancel {
        /// Outcome of the cancel.
        reply: Reply<()>,
    },
    /// Answer a permission request; `option_id: None` cancels it. The reply is
    /// [`DriverError::UnknownPermission`] when no pending request has this id (or the option was not offered):
    /// nothing was answered.
    AnswerPermission {
        /// The request.
        request_id: PermissionRequestId,
        /// The chosen option.
        option_id: Option<String>,
        /// Outcome of the answer.
        reply: Reply<()>,
    },
    /// Stop the agent and end the session.
    Close,
    /// Start a turn with attachments or hidden context (P1); `Prompt` stays for text-only callers. The driver
    /// sends what the agent supports: images only with `capabilities.image_prompts`, else `Unsupported`; text
    /// files as resource blocks or quoted text. The `UserMessage` item shows `input.text` and the attachments.
    PromptWith {
        /// Text, attachments and context.
        input: PromptInput,
        /// Acceptance signal, as for `Prompt`.
        accepted: Reply<()>,
    },
    /// Send a message into the running turn (event contract item 5).
    Steer {
        /// Text and attachments; `context` is ignored.
        input: PromptInput,
        /// How it was delivered.
        reply: Reply<SteerMode>,
    },
    /// Compact the context natively (`capabilities.compact`).
    Compact {
        /// What the summary should keep.
        instructions: Option<String>,
        /// Accepted; the outcome arrives as a `Compaction` item.
        reply: Reply<()>,
    },
    /// Set a session control (model, reasoning, mode, ...). The new values arrive as `ControlsChanged`; a value
    /// the agent refuses is `Rejected`.
    SetControl {
        /// `ControlOption::id`.
        control_id: String,
        /// The new value.
        value: ControlValue,
        /// Accepted.
        reply: Reply<()>,
    },
    /// Answer a question from the agent.
    AnswerQuestion {
        /// The question.
        request_id: QuestionId,
        /// The answer.
        answer: QuestionResolution,
        /// Accepted.
        reply: Reply<()>,
    },
    /// Show the agent's questions to the user as one dialog (P3 CO2). The driver emits it as a question
    /// item; the answer comes back as `AnswerQuestion` with the same `request_id`.
    AskDialog {
        /// The agent request the questions belong to.
        request_id: QuestionId,
        /// One to four questions.
        questions: Vec<QuestionRequest>,
    },
    /// Steer, cancel or delete a sub-agent (`capabilities.subagents`).
    Subagent {
        /// `SubagentInfo::id`.
        subagent_id: String,
        /// What to do.
        action: SubagentAction,
        /// Accepted.
        reply: Reply<()>,
    },
    /// Goal, autonomy, refinement or heartbeat command (gated by the capability of the same name).
    Extension {
        /// The command.
        command: ExtensionCommand,
        /// Its outcome.
        reply: Reply<ExtensionResult>,
    },
    /// Export the session (`capabilities.export`).
    Export {
        /// The format.
        format: ExportFormat,
        /// The exported document.
        reply: Reply<Vec<u8>>,
    },
    /// Ask one lightweight health probe round trip of the agent process.
    ///
    /// The reply is `Ok(())` when the agent answered the probe, and an error when it
    /// answered with an error (an agent without the health method is *not pingable*,
    /// which is a valid answer, not a failure) or when the session is gone. Never
    /// starts a turn and never changes the session state.
    Healthcheck {
        /// Accepted; the outcome of the probe.
        reply: Reply<()>,
    },
}

impl SessionCommand {
    /// Answers the command with `error` if it has a reply channel, so the caller learns why; otherwise drops it.
    /// Drivers use it for every command their agent does not support.
    pub fn refuse(self, error: DriverError) {
        // A send fails only when the caller stopped waiting; nobody is left to tell, so the outcome is dropped.
        let _delivered = match self {
            Self::Prompt { accepted, .. } | Self::PromptWith { accepted, .. } => {
                accepted.send(Err(error)).is_ok()
            }
            Self::Steer { reply, .. } => reply.send(Err(error)).is_ok(),
            Self::Extension { reply, .. } => reply.send(Err(error)).is_ok(),
            Self::Export { reply, .. } => reply.send(Err(error)).is_ok(),
            Self::Compact { reply, .. }
            | Self::SetControl { reply, .. }
            | Self::AnswerQuestion { reply, .. }
            | Self::Healthcheck { reply }
            | Self::Cancel { reply }
            | Self::AnswerPermission { reply, .. }
            | Self::Subagent { reply, .. } => reply.send(Err(error)).is_ok(),
            Self::AskDialog { .. } | Self::Close => false,
        };
    }

    /// Short name for logs and `Unsupported` messages.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Prompt { .. } => "prompt",
            Self::Cancel { .. } => "cancel",
            Self::AnswerPermission { .. } => "answer permission",
            Self::Close => "close",
            Self::PromptWith { .. } => "attachments",
            Self::Steer { .. } => "steering",
            Self::Compact { .. } => "compaction",
            Self::SetControl { .. } => "session controls",
            Self::AnswerQuestion { .. } => "questions",
            Self::AskDialog { .. } => "question dialogs",
            Self::Subagent { .. } => "sub-agent actions",
            Self::Extension { .. } => "session extensions",
            Self::Export { .. } => "export",
            Self::Healthcheck { .. } => "healthcheck",
        }
    }
}
