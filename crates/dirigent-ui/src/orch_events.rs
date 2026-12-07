//! Routes orchestration events into the UI state (CO11). `GlobalEvent::Orch` calls [`apply_orch`].

use dirigent_types::OrchEvent;

use crate::state::AppState;

/// Folds one orchestration event into the question, delegation and halt state.
pub fn apply_orch(state: &mut AppState, event: &OrchEvent) {
    state.ask.apply(event);
    state.delegations.apply(event);
    state.halt.apply(event);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{
        DelegationId, DelegationProgress, QuestionId, QuestionKind, QuestionRequest, SessionId, SessionState,
    };

    #[test]
    fn each_event_reaches_its_state() {
        let mut state = AppState::default();
        let session = SessionId::new("s1");
        let request = QuestionRequest {
            id: QuestionId::new("q1"),
            message: "Which?".into(),
            kind: QuestionKind::Text,
            resolution: None,
        };
        apply_orch(&mut state, &OrchEvent::QuestionAsked { session: session.clone(), request });
        assert_eq!(state.ask.open_sessions(), vec![session]);
        let progress = DelegationProgress {
            status: SessionState::Running,
            turns: 2,
            last_message_excerpt: None,
            updated_at_ms: 5,
        };
        let id = DelegationId::new("d1");
        apply_orch(&mut state, &OrchEvent::DelegationProgress { delegation: id.clone(), progress });
        assert_eq!(state.delegations.card(&id).map(|c| c.turns), Some(2));
        apply_orch(&mut state, &OrchEvent::Halted { engaged: true });
        assert!(state.halt.engaged);
    }
}
