//! Application state and the reducer that folds server messages into it. No browser calls live here.

use std::collections::HashMap;

use dirigent_protocol::api::{BootstrapResponse, TranscriptResponse};
use dirigent_protocol::ws::{ClientMessage, ServerMessage};
use dirigent_types::{AgentInfo, SessionEvent, SessionEventKind, SessionId, SessionInfo, Transcript};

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
    pub fn load_bootstrap(&mut self, bootstrap: &BootstrapResponse) {
        self.agents.clone_from(&bootstrap.agents);
        self.sessions.clone_from(&bootstrap.sessions);
        self.transcripts.clear();
        self.last_seq = Some(bootstrap.event_seq);
    }

    /// Stores a transcript snapshot for its session.
    pub fn load_transcript(&mut self, response: &TranscriptResponse) {
        let mut transcript = Transcript::new();
        for item in &response.items {
            transcript.items.push(item.clone());
        }
        self.transcripts
            .insert(response.session.id.clone(), TranscriptView { transcript, seq: response.event_seq });
        match self.sessions.iter_mut().find(|s| s.id == response.session.id) {
            Some(existing) => existing.clone_from(&response.session),
            None => self.sessions.insert(0, response.session.clone()),
        }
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
            // Global events share the sequence. Applying them is the work of the P1 UI tasks (CV-08 and on);
            // until then only the sequence advances, so the next session event is not taken for a gap.
            ServerMessage::Global { seq, .. } => match self.last_seq {
                Some(last) if seq <= last => Action::None,
                Some(last) if seq == last + 1 => {
                    self.last_seq = Some(seq);
                    Action::None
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
            _ => {}
        }
        if let Some(view) = self.transcripts.get_mut(&event.session_id) {
            // Snapshots already reflect events up to their sequence number; applying them again would duplicate items.
            if seq > view.seq {
                view.transcript.apply(&event.kind);
            }
        }
    }

    fn session_mut(&mut self, id: &SessionId) -> Option<&mut SessionInfo> {
        self.sessions.iter_mut().find(|s| &s.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{AgentId, MessageId, SessionState, TranscriptItem};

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
        });
        state
    }

    fn event(seq: u64, session_id: &str, kind: SessionEventKind) -> ServerMessage {
        ServerMessage::Event { seq, event: SessionEvent { session_id: SessionId::new(session_id), kind } }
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
}
