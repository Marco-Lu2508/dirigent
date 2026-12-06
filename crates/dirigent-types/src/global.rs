//! Events that belong to no session. They share the event sequence with session events (one counter, one replay
//! ring), so a client resumes or resyncs both the same way.

use serde::{Deserialize, Serialize};

use crate::agent_event::AgentEvent;
use crate::browser::BrowserEvent;
use crate::canvas::CanvasEvent;
use crate::catalog::CatalogEvent;
use crate::forge::ForgeEvent;
use crate::git::GitEvent;
use crate::ids::ProjectId;
use crate::logs::LogEvent;
use crate::media::{DesktopEvent, VoiceEvent};
use crate::orch::OrchEvent;
use crate::project::{ProjectInfo, ScriptRunEvent};
use crate::search::SearchEvent;
use crate::settings::Settings;
use crate::terminal::TerminalEvent;
use crate::usage::UsageEvent;

/// An event outside any session. JSON: `{"type": "<snake_case name>", "data": <payload>}`. Payloads stay small
/// (a few KiB); bulk state is announced with a refetch hint, never pushed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum GlobalEvent {
    /// A project was added or changed.
    ProjectUpserted(ProjectInfo),
    /// A project was removed.
    ProjectRemoved {
        /// The project.
        id: ProjectId,
    },
    /// A project script run started, produced output or ended.
    ScriptRun(ScriptRunEvent),
    /// The settings changed; the full new document (boxed: it is the largest payload).
    SettingsChanged(Box<Settings>),
    /// The history index changed; clients refetch what they show when `revision` grew. At most one per second.
    HistoryChanged {
        /// The new revision.
        revision: u64,
    },
    /// The agent catalog, an install job or a login changed.
    Catalog(CatalogEvent),
    /// Something happened in an agent's long-lived service.
    Agent(AgentEvent),
    /// A git repository changed; see [`GitEvent`].
    Git(GitEvent),
    /// A terminal was created, changed, received a frame or closed; see [`TerminalEvent`].
    Terminal(TerminalEvent),
    /// A log entry was stored; see [`LogEvent`].
    Logs(LogEvent),
    /// A content search stream produced an event; see [`SearchEvent`].
    Search {
        /// The search the event belongs to.
        search_id: String,
        /// The event.
        event: SearchEvent,
    },
    /// An orchestration event (delegation progress, task state, questions, halt); see [`OrchEvent`].
    Orch(OrchEvent),
    /// A forge's data changed; see [`ForgeEvent`].
    Forge(ForgeEvent),
    /// Usage was recorded; see [`UsageEvent`].
    Usage(UsageEvent),
    /// A browser event: tab, frame, takeover or blocked navigation; see [`BrowserEvent`].
    Browser(BrowserEvent),
    /// A canvas board changed; see [`CanvasEvent`].
    Canvas(CanvasEvent),
    /// A desktop frame or stop; see [`DesktopEvent`] (P5 PFM0).
    Desktop(DesktopEvent),
    /// A voice event, the local model download progress; see [`VoiceEvent`] (P5 PFM0).
    Voice(VoiceEvent),
}
