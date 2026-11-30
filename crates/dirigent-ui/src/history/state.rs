//! History index revision as the UI has seen it. Pure logic.

/// The newest history index revision the UI has been told about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryState {
    /// The revision; clients refetch what they show when it grows.
    pub revision: u64,
}

impl HistoryState {
    /// Records a revision. Revisions only move forward, so an older one is ignored.
    pub fn apply_revision(&mut self, revision: u64) {
        self.revision = self.revision.max(revision);
    }
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::BootstrapResponse;
    use dirigent_protocol::ws::ServerMessage;
    use dirigent_types::GlobalEvent;

    use crate::state::{Action, AppState};

    fn bootstrapped() -> AppState {
        let mut state = AppState::default();
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![],
            event_seq: 1,
            projects: vec![],
            settings: dirigent_types::Settings::default(),
            runs: vec![],
        });
        state
    }

    #[test]
    fn history_changed_event_moves_the_revision_forward_only() {
        let mut state = bootstrapped();
        let first = state.on_server_message(ServerMessage::Global {
            seq: 2,
            event: GlobalEvent::HistoryChanged { revision: 7 },
        });
        assert_eq!(first, Action::None);
        assert_eq!(state.history.revision, 7);
        state.on_server_message(ServerMessage::Global {
            seq: 3,
            event: GlobalEvent::HistoryChanged { revision: 4 },
        });
        assert_eq!(state.history.revision, 7);
    }
}
