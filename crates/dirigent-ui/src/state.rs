//! Application state and the reducer that folds server messages into it. No browser calls live here.

use std::cmp::Ordering;
use std::collections::HashMap;

use dirigent_protocol::api::{BootstrapResponse, TranscriptResponse};
use dirigent_protocol::ws::{ClientMessage, ServerMessage};
use dirigent_types::{
    ActivityMark, ActivityOutcome, AgentInfo, GlobalEvent, ProjectInfo, ScriptRun, ScriptRunEvent,
    ScriptRunId, SessionDetail, SessionEvent, SessionEventKind, SessionId, SessionInfo, SessionState,
    Settings, Transcript,
};

use crate::agents::state::AgentsState;
use crate::composer_drafts_logic::DraftStore;
use crate::history::state::HistoryState;

/// The main pane's panel, switched by the navigation bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Panel {
    /// The sessions list and the open transcript.
    #[default]
    Sessions,
    /// The activity view of unhandled outcomes.
    Activity,
    /// Projects and run output.
    Projects,
    /// The agent catalog.
    Agents,
    /// Indexed history from earlier runs.
    History,
    /// Admin pages of the Hermes agents.
    Admin,
    /// Settings.
    Settings,
    /// The Git panel: changes, log, branches, stashes and worktrees.
    Git,
    /// The browser pane: the page of a browser tab, takeover, annotations and share.
    Browser,
    /// The canvas board: items positioned on a pannable, zoomable board.
    Canvas,
    /// The task board: tasks grouped by state, with the draft form.
    Tasks,
    /// The dock layout host: the stored layout tree with panels in panes.
    Layout,
    /// The computer-use pane: the virtual desktop's frames and input (shown only when enabled and sandboxed).
    Desktop,
    /// Token usage, cache hit rate, heatmap and cost breakdown.
    Usage,
    /// Automations, cron schedules and heartbeat runs.
    Schedules,
    /// Forge repository panel: issues, pull requests, checks and merges.
    Forge,
    /// Installed skills and MCP capability packs.
    Capabilities,
    /// Personal assistant profiles, rules and push notifications.
    Personal,
    /// Live server and session logs.
    Logs,
}

/// What the activity badge shows for a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityStatus {
    /// Waiting for a permission answer or user input.
    Waiting,
    /// The last turn finished and the user has not looked at it yet.
    Finished,
    /// The last turn failed and the user has not looked at it yet.
    Failed,
    /// The last turn was cancelled and the user has not looked at it yet.
    Cancelled,
}

/// Output of one script run, as far as the UI has received it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOutput {
    /// The text received so far.
    pub text: String,
    /// Byte offset of the next chunk expected.
    pub next_offset: u64,
}

/// Pure activity status of a session, or `None` when there is nothing to show.
#[must_use]
pub fn activity_status(info: &SessionInfo) -> Option<ActivityStatus> {
    if matches!(info.state, SessionState::AwaitingPermission | SessionState::AwaitingInput) {
        return Some(ActivityStatus::Waiting);
    }
    let mark: ActivityMark = info.activity.filter(|mark| mark.unhandled)?;
    Some(match mark.outcome {
        ActivityOutcome::Finished => ActivityStatus::Finished,
        ActivityOutcome::Failed => ActivityStatus::Failed,
        ActivityOutcome::Cancelled => ActivityStatus::Cancelled,
    })
}

/// A transcript loaded from the server, with the event sequence number it reflects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptView {
    /// The items.
    pub transcript: Transcript,
    /// Events up to and including this sequence number are already in `transcript`.
    pub seq: u64,
}

/// Everything the UI shows. Updated only through [`AppState::load_bootstrap`], [`AppState::load_transcript`] and
/// [`AppState::on_server_message`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppState {
    /// Configured agents.
    pub agents: Vec<AgentInfo>,
    /// Sessions, most recently created first.
    pub sessions: Vec<SessionInfo>,
    /// Loaded transcripts by session.
    pub transcripts: HashMap<SessionId, TranscriptView>,
    /// The session shown in the main pane.
    pub open: Option<SessionId>,
    /// Sequence number of the last event applied; `None` until the first bootstrap.
    pub last_seq: Option<u64>,
    /// Detail of each session, filled by the transcript load and kept current by events.
    pub details: HashMap<SessionId, SessionDetail>,
    /// Archived sessions, loaded on demand.
    pub archived: Vec<SessionInfo>,
    /// Projects, by sort order as the server sent them.
    pub projects: Vec<ProjectInfo>,
    /// Settings document.
    pub settings: Settings,
    /// Script runs, newest first.
    pub runs: Vec<ScriptRun>,
    /// Output received per run.
    pub run_output: HashMap<ScriptRunId, RunOutput>,
    /// Runs whose output lost a chunk and must be fetched again.
    pub needs_refetch: Vec<ScriptRunId>,
    /// The main pane's panel.
    pub panel: Panel,
    /// Whether the sidebar lists archived sessions.
    pub show_archived: bool,
    /// Text the composer should be prefilled with (for example after a fork).
    pub prefill: Option<String>,
    /// Composer drafts per session (plus the welcome draft): text, tray and attachments never cross sessions.
    pub drafts: DraftStore,
    /// Dictation state fed by the voice events (the local model download progress).
    pub voice: crate::voice::logic::VoiceUi,
    /// The agent catalog, install jobs and roster.
    pub catalog: AgentsState,
    /// The computer-use pane: the last status and the newest frame.
    pub desktop: crate::desktop::DesktopState,
    /// History index revision.
    pub history: HistoryState,
    /// Git repository state of the Git panel.
    pub git: crate::git::state::GitState,
    /// Terminals and the terminal tabs.
    pub terminals: crate::terminal::state::TerminalsState,
    /// The Logs viewer: entries, filter and follow state.
    pub logs: crate::logs::LogsState,
    /// The browser pane's state: tabs, frames, takeover mirror, pacing and pending annotations.
    pub browser: crate::browser::state::BrowserState,
    /// The canvas board shown by the canvas pane: items, camera and selection.
    pub canvas: crate::canvas::state::CanvasState,
    /// The forge pane: accounts, lists, checks, the merge dialog and the stale forges.
    pub forge: crate::forge::state::ForgeState,
    /// The usage pane: the views fetched and the revision the server announced.
    pub usage: crate::usage::UsageState,
    /// The task board: tasks, the project filter and the orchestration events folded into it.
    pub tasks: crate::tasks::state::TaskBoardState,
    /// Questions agents asked and the dialogs built from them (CO11).
    pub ask: crate::ask_state::AskState,
    /// Delegation progress cards (CO11).
    pub delegations: crate::delegation::DelegationsState,
    /// Whether the global halt is engaged (CO11).
    pub halt: crate::halt_banner::HaltState,
    /// The content search of the search panel, filled from `GlobalEvent::Search`.
    pub content_search: crate::search::ContentSearch,
}

/// What the browser glue must do after a server message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Nothing.
    None,
    /// Send this message on the WebSocket.
    Send(ClientMessage),
    /// State is stale: reload bootstrap and the open transcript.
    Resync,
}

impl AppState {
    /// Replaces agents and sessions with the server's view. Loaded transcripts are dropped because they may be stale.
    /// An open session the server no longer lists (active or archived) is closed instead of pointing at nothing.
    pub fn load_bootstrap(&mut self, bootstrap: &BootstrapResponse) {
        self.agents.clone_from(&bootstrap.agents);
        self.sessions.clone_from(&bootstrap.sessions);
        if self.open.as_ref().is_some_and(|id| {
            !self.sessions.iter().any(|s| &s.id == id) && !self.archived.iter().any(|s| &s.id == id)
        }) {
            self.open = None;
        }
        self.transcripts.clear();
        self.projects.clone_from(&bootstrap.projects);
        self.settings = bootstrap.settings.clone();
        self.runs.clone_from(&bootstrap.runs);
        self.last_seq = Some(bootstrap.event_seq);
        self.browser.set_own(if bootstrap.browser_available { &bootstrap.browser_session } else { "" });
        self.browser.set_unavailable_reason(bootstrap.browser_unavailable_reason.clone());
    }

    /// Stores a transcript snapshot for its session.
    pub fn load_transcript(&mut self, response: &TranscriptResponse) {
        let mut transcript = Transcript::new();
        for item in &response.items {
            transcript.items.push(item.clone());
        }
        self.transcripts
            .insert(response.session.id.clone(), TranscriptView { transcript, seq: response.event_seq });
        self.details.insert(response.session.id.clone(), response.detail.clone());
        match self.sessions.iter_mut().find(|s| s.id == response.session.id) {
            Some(existing) => existing.clone_from(&response.session),
            None => self.sessions.insert(0, response.session.clone()),
        }
    }

    /// Number of sessions needing the user: waiting, or with an unhandled finished, failed or cancelled turn.
    #[must_use]
    pub fn attention_count(&self) -> usize {
        self.sessions.iter().filter(|info| activity_status(info).is_some()).count()
    }

    /// Folds one server message into the state and says what to do next.
    ///
    /// Events must arrive with sequence numbers that increase by one. A duplicate is ignored; a gap, or an event
    /// before any bootstrap, returns [`Action::Resync`] and is not applied.
    pub fn on_server_message(&mut self, message: ServerMessage) -> Action {
        match message {
            ServerMessage::Hello { .. } => match self.last_seq {
                Some(since) => Action::Send(ClientMessage::Resume { since }),
                None => Action::None,
            },
            ServerMessage::Event { seq, event } => match self.last_seq {
                Some(last) if seq <= last => Action::None,
                Some(last) if seq == last + 1 => {
                    self.last_seq = Some(seq);
                    self.apply_event(seq, &event);
                    Action::None
                }
                // Before any bootstrap, or after a gap: the event cannot be applied safely.
                _ => Action::Resync,
            },
            // Global events share the sequence: apply them, then advance the sequence.
            ServerMessage::Global { seq, event } => match self.last_seq {
                Some(last) if seq <= last => Action::None,
                Some(last) if seq == last + 1 => {
                    self.last_seq = Some(seq);
                    self.apply_global(&event)
                }
                _ => Action::Resync,
            },

            ServerMessage::Resync { .. } => Action::Resync,
            ServerMessage::Pong => Action::None,
        }
    }

    fn apply_event(&mut self, seq: u64, event: &SessionEvent) {
        match &event.kind {
            SessionEventKind::Created(info) => {
                self.sessions.retain(|s| s.id != info.id);
                self.sessions.insert(0, info.clone());
            }
            SessionEventKind::StateChanged(state) => {
                if let Some(session) = self.session_mut(&event.session_id) {
                    session.state = state.clone();
                }
            }
            SessionEventKind::TitleChanged(title) => {
                if let Some(session) = self.session_mut(&event.session_id) {
                    title.clone_into(&mut session.title);
                }
            }
            SessionEventKind::Closed => {
                if let Some(session) = self.session_mut(&event.session_id) {
                    session.state = dirigent_types::SessionState::Closed;
                }
            }
            SessionEventKind::QueueChanged(queue) => {
                self.detail_mut(&event.session_id).queue = queue.clone();
            }
            SessionEventKind::UsageUpdated(usage) => {
                self.detail_mut(&event.session_id).usage = Some(usage.clone());
            }
            SessionEventKind::CommandsChanged(commands) => {
                self.detail_mut(&event.session_id).commands.clone_from(commands);
            }
            // Prime extras live in the session detail; its own reducer folds them.
            SessionEventKind::CapabilitiesChanged(_)
            | SessionEventKind::ControlsChanged(_)
            | SessionEventKind::GoalUpdated(_)
            | SessionEventKind::AutonomyUpdated(_)
            | SessionEventKind::RefinementUpdated(_)
            | SessionEventKind::HeartbeatUpdated(_)
            | SessionEventKind::SubagentsUpdated { .. } => {
                self.detail_mut(&event.session_id).apply(&event.kind);
            }
            SessionEventKind::ActivityChanged(mark) => {
                if let Some(session) = self.session_mut(&event.session_id) {
                    session.activity = Some(*mark);
                }
            }
            SessionEventKind::ArchivedChanged { archived_at_ms } => {
                self.apply_archived(&event.session_id, *archived_at_ms);
            }
            SessionEventKind::Deleted => {
                self.sessions.retain(|s| s.id != event.session_id);
                self.details.remove(&event.session_id);
                self.transcripts.remove(&event.session_id);
                self.drafts.forget_session(&event.session_id);
                if self.open.as_ref() == Some(&event.session_id) {
                    self.open = None;
                }
            }
            _ => {}
        }
        if let Some(view) = self.transcripts.get_mut(&event.session_id) {
            // Snapshots already reflect events up to their sequence number; applying them again would duplicate items.
            if seq > view.seq {
                view.transcript.apply(&event.kind);
            }
        }
    }

    /// Moves a session between the active list and the archived list.
    fn apply_archived(&mut self, id: &SessionId, archived_at_ms: Option<i64>) {
        if archived_at_ms.is_some() {
            if let Some(pos) = self.sessions.iter().position(|s| &s.id == id) {
                let mut info = self.sessions.remove(pos);
                info.archived_at_ms = archived_at_ms;
                self.archived.retain(|s| &s.id != id);
                self.archived.push(info);
            }
        } else if let Some(pos) = self.archived.iter().position(|s| &s.id == id) {
            let mut info = self.archived.remove(pos);
            info.archived_at_ms = None;
            self.sessions.insert(0, info);
        }
    }

    /// Applies one global event. Returns the action the glue must take.
    fn apply_global(&mut self, event: &GlobalEvent) -> Action {
        match event {
            GlobalEvent::ProjectUpserted(project) => {
                self.projects.retain(|p| p.id != project.id);
                self.projects.push(project.clone());
                self.projects.sort_by_key(|p| p.sort_order);
            }
            GlobalEvent::ProjectRemoved { id } => {
                self.projects.retain(|p| &p.id != id);
                for session in &mut self.sessions {
                    if session.project_id.as_ref() == Some(id) {
                        session.project_id = None;
                    }
                }
            }
            GlobalEvent::SettingsChanged(settings) => self.settings = (**settings).clone(),
            GlobalEvent::ScriptRun(run_event) => return self.apply_run(run_event),
            GlobalEvent::HistoryChanged { revision } => self.history.apply_revision(*revision),
            GlobalEvent::Catalog(catalog) => self.catalog.apply_catalog(catalog),
            GlobalEvent::Agent(agent) => self.catalog.apply_agent(agent),
            GlobalEvent::Git(event) => return self.git.apply_event(event),
            GlobalEvent::Terminal(event) => self.terminals.apply_event(event),
            GlobalEvent::Logs(event) => self.logs.apply_event(event),
            GlobalEvent::Browser(event) => self.browser.apply_event(event),
            GlobalEvent::Canvas(event) => self.canvas.apply(event),
            GlobalEvent::Forge(event) => crate::forge::apply(&mut self.forge, event),
            GlobalEvent::Usage(event) => crate::usage::apply(&mut self.usage, event),
            GlobalEvent::Orch(event) => {
                crate::tasks::apply(&mut self.tasks, event);
                crate::orch_events::apply_orch(self, event);
            }
            GlobalEvent::Search { search_id, event } => {
                crate::search::apply_event(&mut self.content_search, search_id, event);
            }
            GlobalEvent::Desktop(event) => crate::desktop::apply_event(&mut self.desktop, event),
            GlobalEvent::Voice(event) => self.voice.apply(event),
        }
        Action::None
    }

    fn apply_run(&mut self, event: &ScriptRunEvent) -> Action {
        match event {
            ScriptRunEvent::Started(run) | ScriptRunEvent::Ended(run) => {
                self.runs.retain(|r| r.id != run.id);
                self.runs.insert(0, run.clone());
                Action::None
            }
            ScriptRunEvent::Output { run_id, offset, text } => {
                let output = self.run_output.entry(run_id.clone()).or_default();
                match offset.cmp(&output.next_offset) {
                    Ordering::Equal => {
                        output.text.push_str(text);
                        output.next_offset += text.len() as u64;
                    }
                    Ordering::Greater => {
                        // A chunk was lost: fetch the output again rather than guess.
                        if !self.needs_refetch.contains(run_id) {
                            self.needs_refetch.push(run_id.clone());
                        }
                    }
                    // A repeated chunk: already applied.
                    Ordering::Less => {}
                }
                Action::None
            }
        }
    }

    fn session_mut(&mut self, id: &SessionId) -> Option<&mut SessionInfo> {
        self.sessions.iter_mut().find(|s| &s.id == id)
    }

    fn detail_mut(&mut self, id: &SessionId) -> &mut SessionDetail {
        self.details.entry(id.clone()).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{
        ActivityMark, ActivityOutcome, AgentId, GlobalEvent, MessageId, ProjectId, ProjectInfo, QueueState,
        ScriptId, ScriptRun, ScriptRunEvent, ScriptRunId, ScriptRunStatus, SessionState, Settings,
        TranscriptItem,
    };

    fn session(id: &str, title: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            agent_id: AgentId::new("fake"),
            title: title.into(),
            cwd: "/work".into(),
            state: SessionState::Idle,
            created_at_ms: 0,
            updated_at_ms: 0,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        }
    }

    fn bootstrapped(seq: u64) -> AppState {
        let mut state = AppState::default();
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![session("s1", "old")],
            event_seq: seq,
            projects: vec![],
            settings: dirigent_types::Settings::default(),
            runs: vec![],
            browser_session: String::new(),
            browser_available: false,
            browser_unavailable_reason: None,
        });
        state
    }

    fn event(seq: u64, session_id: &str, kind: SessionEventKind) -> ServerMessage {
        ServerMessage::Event { seq, event: SessionEvent { session_id: SessionId::new(session_id), kind } }
    }

    fn controls(value: &str) -> dirigent_types::SessionControls {
        dirigent_types::SessionControls {
            options: vec![dirigent_types::ControlOption {
                id: "model".into(),
                name: "Model".into(),
                description: None,
                kind: dirigent_types::ControlKind::Model,
                source: dirigent_types::ControlSource::ConfigOption,
                value: dirigent_types::ControlValue::Select(value.into()),
                choices: vec![],
            }],
        }
    }

    #[test]
    fn reload_fills_controls_and_a_later_controls_changed_replaces_them() {
        let mut state = bootstrapped(5);
        state.load_transcript(&TranscriptResponse {
            session: session("s1", "old"),
            items: vec![],
            event_seq: 5,
            detail: SessionDetail { controls: Some(controls("a")), ..SessionDetail::default() },
        });
        assert_eq!(state.details[&SessionId::new("s1")].controls, Some(controls("a")));

        state.on_server_message(event(6, "s1", SessionEventKind::ControlsChanged(controls("b"))));
        assert_eq!(state.details[&SessionId::new("s1")].controls, Some(controls("b")));
    }

    #[test]
    fn created_session_goes_to_the_top_and_state_changes_update_the_badge() {
        let mut state = bootstrapped(5);
        let action = state.on_server_message(event(6, "s2", SessionEventKind::Created(session("s2", "new"))));
        assert_eq!(action, Action::None);
        assert_eq!(state.sessions[0].id, SessionId::new("s2"));
        assert_eq!(state.sessions.len(), 2);

        state.on_server_message(event(7, "s2", SessionEventKind::StateChanged(SessionState::Running)));
        assert_eq!(state.sessions[0].state, SessionState::Running);
        assert_eq!(state.last_seq, Some(7));
    }

    #[test]
    fn prime_events_reach_the_session_detail() {
        let mut state = bootstrapped(5);
        let goal = dirigent_types::GoalInfo {
            id: None,
            objective: "ship".into(),
            status: dirigent_types::GoalStatus::Active,
            token_budget: Some(10),
            tokens_used: 1,
            time_used_seconds: 0,
            continuations_used: 0,
            last_reason: None,
            last_error: None,
        };
        state.on_server_message(event(6, "s1", SessionEventKind::GoalUpdated(Some(goal))));
        let caps = dirigent_types::AgentCapabilities { goals: true, ..Default::default() };
        state.on_server_message(event(7, "s1", SessionEventKind::CapabilitiesChanged(caps)));
        let detail = &state.details[&SessionId::new("s1")];
        assert_eq!(detail.goal.as_ref().map(|g| g.objective.as_str()), Some("ship"));
        assert!(detail.capabilities.goals);
    }

    #[test]
    fn events_for_the_open_session_update_its_transcript() {
        let mut state = bootstrapped(5);
        state.load_transcript(&TranscriptResponse {
            session: session("s1", "old"),
            items: vec![TranscriptItem::UserMessage {
                id: MessageId::new("u1"),
                text: "hi".into(),
                attachments: vec![],
            }],
            event_seq: 5,
            detail: dirigent_types::SessionDetail::default(),
        });
        state.open = Some(SessionId::new("s1"));
        state.on_server_message(event(
            6,
            "s1",
            SessionEventKind::AgentMessageChunk { id: MessageId::new("m1"), text: "Hel".into() },
        ));
        state.on_server_message(event(
            7,
            "s1",
            SessionEventKind::AgentMessageChunk { id: MessageId::new("m1"), text: "lo".into() },
        ));
        let items = &state.transcripts[&SessionId::new("s1")].transcript.items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[1], TranscriptItem::AgentMessage { id: MessageId::new("m1"), text: "Hello".into() });
    }

    #[test]
    fn snapshot_is_not_updated_twice_by_events_it_already_contains() {
        let mut state = bootstrapped(5);
        state.load_transcript(&TranscriptResponse {
            session: session("s1", "old"),
            items: vec![TranscriptItem::Notice {
                level: dirigent_types::NoticeLevel::Info,
                text: "snap".into(),
            }],
            event_seq: 7,
            detail: dirigent_types::SessionDetail::default(),
        });
        state.on_server_message(event(
            6,
            "s1",
            SessionEventKind::ItemAdded(TranscriptItem::Notice {
                level: dirigent_types::NoticeLevel::Info,
                text: "old".into(),
            }),
        ));
        state.on_server_message(event(7, "s1", SessionEventKind::Closed));
        assert_eq!(state.transcripts[&SessionId::new("s1")].transcript.items.len(), 1);
    }

    #[test]
    fn global_events_advance_the_sequence() {
        let mut state = bootstrapped(5);
        let global = |seq| ServerMessage::Global {
            seq,
            event: dirigent_types::GlobalEvent::HistoryChanged { revision: 1 },
        };
        assert_eq!(state.on_server_message(global(6)), Action::None);
        assert_eq!(state.on_server_message(global(6)), Action::None, "duplicate");
        assert_eq!(state.on_server_message(event(7, "s1", SessionEventKind::Closed)), Action::None);
        assert_eq!(state.last_seq, Some(7));
        assert_eq!(state.on_server_message(global(9)), Action::Resync, "gap");
    }

    #[test]
    fn gap_requests_resync_and_is_not_applied() {
        let mut state = bootstrapped(5);
        let action = state.on_server_message(event(7, "s1", SessionEventKind::Closed));
        assert_eq!(action, Action::Resync);
        assert_eq!(state.last_seq, Some(5));
        assert_eq!(state.sessions[0].state, SessionState::Idle);
    }

    #[test]
    fn duplicate_is_ignored_and_hello_asks_for_resume() {
        let mut state = bootstrapped(5);
        assert_eq!(state.on_server_message(event(5, "s1", SessionEventKind::Closed)), Action::None);
        assert_eq!(state.sessions[0].state, SessionState::Idle);
        let hello = ServerMessage::Hello { protocol_version: 1, server_seq: 9 };
        assert_eq!(state.on_server_message(hello), Action::Send(ClientMessage::Resume { since: 5 }));
        assert_eq!(state.on_server_message(ServerMessage::Resync { server_seq: 9 }), Action::Resync);
    }

    fn project(id: &str) -> ProjectInfo {
        ProjectInfo {
            id: ProjectId::new(id),
            name: id.into(),
            path: format!("/work/{id}"),
            color: None,
            default_agent: None,
            sort_order: 0,
            scripts: vec![],
            created_at_ms: 0,
        }
    }

    fn run(id: &str, project_id: &str) -> ScriptRun {
        ScriptRun {
            id: ScriptRunId::new(id),
            project_id: ProjectId::new(project_id),
            script_id: ScriptId::new("s1"),
            name: "build".into(),
            status: ScriptRunStatus::Running,
            started_at_ms: 0,
            ended_at_ms: None,
            exit_code: None,
            output_len: 0,
            terminal_id: None,
        }
    }

    fn global(seq: u64, event: GlobalEvent) -> ServerMessage {
        ServerMessage::Global { seq, event }
    }

    #[test]
    fn a_git_event_marks_the_git_state_stale() {
        let mut state = bootstrapped(4);
        state.git.status = Some(dirigent_types::RepoStatus {
            root: "/r".to_owned(),
            head: dirigent_types::HeadInfo {
                branch: None,
                oid: None,
                detached: false,
                unborn: false,
                upstream: None,
                ahead: None,
                behind: None,
            },
            entries: Vec::new(),
            operation: None,
            truncated: false,
            revision: 0,
        });
        let event = dirigent_types::GitEvent::Changed {
            root: "/r".to_owned(),
            head: true,
            index: false,
            refs: false,
            operation: false,
            revision: 2,
        };
        assert_eq!(state.on_server_message(global(5, GlobalEvent::Git(event))), Action::None);
        assert!(state.git.stale);
    }

    #[test]
    fn queue_activity_archive_and_delete_update_the_session() {
        let mut state = bootstrapped(5);
        state.on_server_message(event(
            6,
            "s1",
            SessionEventKind::QueueChanged(QueueState { items: vec![], paused: true }),
        ));
        assert!(state.details[&SessionId::new("s1")].queue.paused);

        let mark = ActivityMark { at_ms: 9, outcome: ActivityOutcome::Finished, unhandled: true };
        state.on_server_message(event(7, "s1", SessionEventKind::ActivityChanged(mark)));
        assert_eq!(state.sessions[0].activity, Some(mark));

        state.on_server_message(event(
            8,
            "s1",
            SessionEventKind::ArchivedChanged { archived_at_ms: Some(10) },
        ));
        assert_eq!(state.sessions, Vec::new());
        assert_eq!(state.archived.len(), 1);
        assert_eq!(state.archived[0].archived_at_ms, Some(10));

        state.on_server_message(event(9, "s2", SessionEventKind::Created(session("s2", "two"))));
        state.load_transcript(&TranscriptResponse {
            session: session("s2", "two"),
            items: vec![],
            event_seq: 9,
            detail: dirigent_types::SessionDetail::default(),
        });
        state.open = Some(SessionId::new("s2"));
        state.on_server_message(event(10, "s2", SessionEventKind::Deleted));
        assert!(state.sessions.iter().all(|s| s.id != SessionId::new("s2")));
        assert!(!state.details.contains_key(&SessionId::new("s2")));
        assert!(!state.transcripts.contains_key(&SessionId::new("s2")));
        assert_eq!(state.open, None);
    }

    #[test]
    fn project_removal_clears_session_links_and_settings_are_replaced() {
        let mut state = bootstrapped(5);
        state.projects.push(project("p1"));
        state.sessions[0].project_id = Some(ProjectId::new("p1"));

        state.on_server_message(global(6, GlobalEvent::ProjectRemoved { id: ProjectId::new("p1") }));
        assert_eq!(state.projects, Vec::new());
        assert_eq!(state.sessions[0].project_id, None);

        state.on_server_message(global(7, GlobalEvent::ProjectUpserted(project("p2"))));
        assert_eq!(state.projects.len(), 1);

        let mut settings = Settings::default();
        settings.general.project_roots = vec!["/x".into()];
        state.on_server_message(global(8, GlobalEvent::SettingsChanged(Box::new(settings.clone()))));
        assert_eq!(state.settings, settings);
    }

    #[test]
    fn script_output_appends_in_order_and_ignores_repeats() {
        let mut state = bootstrapped(5);
        let r1 = ScriptRunId::new("r1");
        state.on_server_message(global(6, GlobalEvent::ScriptRun(ScriptRunEvent::Started(run("r1", "p1")))));
        assert_eq!(state.runs[0].id, r1);

        let chunk = |offset, text: &str| {
            global(
                0,
                GlobalEvent::ScriptRun(ScriptRunEvent::Output {
                    run_id: r1.clone(),
                    offset,
                    text: text.into(),
                }),
            )
        };
        let seq = |s: &mut AppState, n: u64, m: ServerMessage| {
            let ServerMessage::Global { event, .. } = m else { unreachable!() };
            s.on_server_message(ServerMessage::Global { seq: n, event })
        };
        seq(&mut state, 7, chunk(0, "abc"));
        seq(&mut state, 8, chunk(3, "de"));
        assert_eq!(state.run_output[&r1].text, "abcde");
        assert_eq!(state.run_output[&r1].next_offset, 5);

        seq(&mut state, 9, chunk(0, "abc"));
        assert_eq!(state.run_output[&r1].text, "abcde", "repeated chunk is ignored");

        seq(&mut state, 10, chunk(9, "zz"));
        assert_eq!(state.run_output[&r1].text, "abcde", "a gap is not applied");
        assert!(state.needs_refetch.contains(&r1), "a gap marks the run for a refetch");
    }

    #[test]
    fn sequence_jump_after_a_global_message_requests_resync() {
        let mut state = bootstrapped(5);
        assert_eq!(
            state.on_server_message(global(6, GlobalEvent::HistoryChanged { revision: 1 })),
            Action::None
        );
        assert_eq!(state.on_server_message(event(8, "s1", SessionEventKind::Closed)), Action::Resync);
        assert_eq!(state.last_seq, Some(6));
    }

    #[test]
    fn bootstrap_fills_projects_settings_and_runs() {
        let mut settings = Settings::default();
        settings.general.project_roots = vec!["/root".into()];
        let mut state = AppState::default();
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![],
            event_seq: 3,
            projects: vec![project("p1")],
            settings: settings.clone(),
            runs: vec![run("r1", "p1")],
            browser_session: String::new(),
            browser_available: false,
            browser_unavailable_reason: None,
        });
        assert_eq!(state.projects.len(), 1);
        assert_eq!(state.settings, settings);
        assert_eq!(state.runs.len(), 1);
    }

    #[test]
    fn bootstrap_closes_an_open_session_the_server_dropped() {
        let mut state = bootstrapped(5);
        state.open = Some(SessionId::new("s1"));
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![session("s2", "two")],
            event_seq: 6,
            projects: vec![],
            settings: Settings::default(),
            runs: vec![],
            browser_session: String::new(),
            browser_available: false,
            browser_unavailable_reason: None,
        });
        assert_eq!(state.open, None, "the deleted session must not stay open");

        // A still-listed (or archived) open session survives a reload.
        state.open = Some(SessionId::new("s2"));
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![session("s2", "two")],
            event_seq: 7,
            projects: vec![],
            settings: Settings::default(),
            runs: vec![],
            browser_session: String::new(),
            browser_available: false,
            browser_unavailable_reason: None,
        });
        assert_eq!(state.open, Some(SessionId::new("s2")));
    }

    #[test]
    fn activity_status_and_attention_count() {
        let mut waiting = session("w", "waiting");
        waiting.state = SessionState::AwaitingPermission;
        let mut finished = session("f", "finished");
        finished.activity =
            Some(ActivityMark { at_ms: 1, outcome: ActivityOutcome::Finished, unhandled: true });
        let mut handled = session("h", "handled");
        handled.activity =
            Some(ActivityMark { at_ms: 1, outcome: ActivityOutcome::Failed, unhandled: false });
        assert_eq!(activity_status(&waiting), Some(ActivityStatus::Waiting));
        assert_eq!(activity_status(&finished), Some(ActivityStatus::Finished));
        assert_eq!(activity_status(&handled), None);

        let state = AppState {
            sessions: vec![waiting, finished, handled, session("n", "none")],
            ..AppState::default()
        };
        assert_eq!(state.attention_count(), 2);
    }
}
