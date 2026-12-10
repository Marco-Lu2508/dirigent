//! Session detail: the metadata of one open session, and the reducer that folds the metadata events into it.

use serde::{Deserialize, Serialize};

use crate::agent::AgentCapabilities;
use crate::context::{AgentCommandInfo, ContextUsage};
use crate::controls::SessionControls;
use crate::event::SessionEventKind;
use crate::extras::{AutonomyInfo, GoalInfo, RefinementInfo};
use crate::queue::QueueState;
use crate::schedule::ScheduledJob;
use crate::subagent::{SUBAGENT_LIMIT, SubagentInfo};

/// Everything about a session beyond its [`crate::SessionInfo`] and transcript: loaded with the transcript of
/// the one open session (`TranscriptResponse::detail`) and kept current by [`SessionDetail::apply`]. The server
/// keeps the same value in the session row, so a reload or a restart shows the same state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionDetail {
    /// What the session supports, as last reported.
    pub capabilities: AgentCapabilities,
    /// The agent's slash commands.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<AgentCommandInfo>,
    /// Context usage, as last reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<ContextUsage>,
    /// The message queue.
    pub queue: QueueState,
    /// Model, reasoning, mode and other pickers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controls: Option<SessionControls>,
    /// The goal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalInfo>,
    /// Autonomy settings and counters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<AutonomyInfo>,
    /// Sub-agents, in the order they first appeared; at most [`SUBAGENT_LIMIT`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<SubagentInfo>,
    /// The latest refinement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refinement: Option<RefinementInfo>,
    /// The session's own heartbeat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heartbeat: Option<ScheduledJob>,
}

impl SessionDetail {
    /// Applies one event. Transcript, lifecycle and server-only events leave the detail unchanged.
    pub fn apply(&mut self, event: &SessionEventKind) {
        match event {
            SessionEventKind::CapabilitiesChanged(capabilities) => self.capabilities = *capabilities,
            SessionEventKind::CommandsChanged(commands) => commands.clone_into(&mut self.commands),
            SessionEventKind::UsageUpdated(usage) => self.usage = Some(usage.clone()),
            SessionEventKind::QueueChanged(queue) => queue.clone_into(&mut self.queue),
            SessionEventKind::ControlsChanged(controls) => self.controls = Some(controls.clone()),
            SessionEventKind::GoalUpdated(goal) => goal.clone_into(&mut self.goal),
            SessionEventKind::AutonomyUpdated(autonomy) => self.autonomy = Some(autonomy.clone()),
            SessionEventKind::RefinementUpdated(refinement) => self.refinement = Some(refinement.clone()),
            SessionEventKind::HeartbeatUpdated(heartbeat) => heartbeat.clone_into(&mut self.heartbeat),
            SessionEventKind::SubagentsUpdated { changed, removed, resync } => {
                self.update_subagents(changed, removed, *resync);
            }
            SessionEventKind::SubagentMessage(_)
            | SessionEventKind::Created(_)
            | SessionEventKind::StateChanged(_)
            | SessionEventKind::TitleChanged(_)
            | SessionEventKind::ItemAdded(_)
            | SessionEventKind::AgentMessageChunk { .. }
            | SessionEventKind::ThoughtChunk { .. }
            | SessionEventKind::ToolCallUpdated(_)
            | SessionEventKind::PlanUpdated { .. }
            | SessionEventKind::PermissionResolved { .. }
            | SessionEventKind::TurnEnded { .. }
            | SessionEventKind::Closed
            | SessionEventKind::QuestionResolved { .. }
            | SessionEventKind::TranscriptReplaced { .. }
            | SessionEventKind::AgentBound(_)
            | SessionEventKind::ArchivedChanged { .. }
            | SessionEventKind::ActivityChanged(_)
            | SessionEventKind::Deleted => {}
        }
    }

    fn update_subagents(&mut self, changed: &[SubagentInfo], removed: &[String], resync: bool) {
        if resync {
            self.subagents.clear();
        }
        self.subagents.retain(|known| !removed.contains(&known.id));
        for info in changed {
            match self.subagents.iter_mut().find(|known| known.id == info.id) {
                Some(known) => info.clone_into(known),
                None => self.subagents.push(info.clone()),
            }
        }
        // Over the cap: drop the oldest finished entries first; running ones always stay.
        while self.subagents.len() > SUBAGENT_LIMIT {
            match self.subagents.iter().position(|info| info.status.is_finished()) {
                Some(index) => {
                    self.subagents.remove(index);
                }
                None => break,
            }
        }
    }
}
