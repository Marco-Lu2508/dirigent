//! The pure cut of a fork: which events of the source a fork keeps, and where its composer prefill comes from.

use dirigent_protocol::api::ForkAnchor;
use dirigent_types::{MessageId, SessionEventKind, TranscriptItem};
use thiserror::Error;

/// Why a fork cannot start at its anchor. The fork route maps each variant to one HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ForkError {
    /// The reply the fork starts after has not ended yet (409).
    #[error("the agent reply has not finished")]
    TurnRunning,
    /// No message in the session has the anchor id (404).
    #[error("message not found")]
    UnknownMessage,
    /// The anchor id belongs to a message of the wrong kind for this anchor (400).
    #[error("the message is not valid for this fork anchor")]
    WrongKind,
}

/// The events a fork keeps and the text that prefills its composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkCut {
    /// The copied events, in source order.
    pub events: Vec<SessionEventKind>,
    /// Text for the composer; set by a `BeforeMessage` anchor only.
    pub prefill: Option<String>,
}

/// The role a message plays in a session, as far as an anchor is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Agent,
    User,
    Other,
}

/// Cuts a source session's events at an anchor.
///
/// `AfterReply` keeps everything up to and including the first `TurnEnded` at or after the agent reply's first event.
/// `BeforeMessage` keeps everything before the user message and returns its text as the prefill.
///
/// # Errors
///
/// [`ForkError::TurnRunning`] when the reply has no `TurnEnded` yet, [`ForkError::UnknownMessage`] when no event
/// carries the anchor id, [`ForkError::WrongKind`] when the id names a message of the other kind.
pub fn cut_events(events: &[SessionEventKind], anchor: &ForkAnchor) -> Result<ForkCut, ForkError> {
    match anchor {
        ForkAnchor::AfterReply { message_id } => after_reply(events, message_id),
        ForkAnchor::BeforeMessage { message_id } => before_message(events, message_id),
    }
}

fn after_reply(events: &[SessionEventKind], id: &MessageId) -> Result<ForkCut, ForkError> {
    let (start, role) = locate(events, id)?;
    if role != Role::Agent {
        return Err(ForkError::WrongKind);
    }
    let end = events[start..]
        .iter()
        .position(|kind| matches!(kind, SessionEventKind::TurnEnded { .. }))
        .map(|offset| start + offset)
        .ok_or(ForkError::TurnRunning)?;
    Ok(ForkCut { events: kept(&events[..=end]), prefill: None })
}

fn before_message(events: &[SessionEventKind], id: &MessageId) -> Result<ForkCut, ForkError> {
    let (index, role) = locate(events, id)?;
    if role != Role::User {
        return Err(ForkError::WrongKind);
    }
    let SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. }) = &events[index] else {
        return Err(ForkError::WrongKind);
    };
    Ok(ForkCut { events: kept(&events[..index]), prefill: Some(text.clone()) })
}

/// The first event that carries the id, with the role it gives the message.
fn locate(events: &[SessionEventKind], id: &MessageId) -> Result<(usize, Role), ForkError> {
    events
        .iter()
        .enumerate()
        .find_map(|(index, kind)| role_of(kind, id).map(|role| (index, role)))
        .ok_or(ForkError::UnknownMessage)
}

/// The role an event gives to the message with `id`, if the event carries that id.
fn role_of(kind: &SessionEventKind, id: &MessageId) -> Option<Role> {
    match kind {
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id: message, .. }) if message == id => {
            Some(Role::User)
        }
        SessionEventKind::ItemAdded(TranscriptItem::AgentMessage { id: message, .. })
        | SessionEventKind::AgentMessageChunk { id: message, .. }
            if message == id =>
        {
            Some(Role::Agent)
        }
        SessionEventKind::ItemAdded(TranscriptItem::Thought { id: message, .. })
        | SessionEventKind::ThoughtChunk { id: message, .. }
            if message == id =>
        {
            Some(Role::Other)
        }
        _ => None,
    }
}

/// The events a fork copies. Session metadata (state, title, usage, queue, activity, controls) is never copied.
fn kept(events: &[SessionEventKind]) -> Vec<SessionEventKind> {
    events
        .iter()
        .filter(|kind| {
            matches!(
                kind,
                SessionEventKind::ItemAdded(_)
                    | SessionEventKind::AgentMessageChunk { .. }
                    | SessionEventKind::ThoughtChunk { .. }
                    | SessionEventKind::ToolCallUpdated(_)
                    | SessionEventKind::PlanUpdated { .. }
                    | SessionEventKind::PermissionResolved { .. }
                    | SessionEventKind::QuestionResolved { .. }
                    | SessionEventKind::TranscriptReplaced { .. }
                    | SessionEventKind::TurnEnded { .. }
            )
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use dirigent_types::{
        MessageId, PermissionRequestId, PermissionResolution, SessionEventKind, SessionState, StopReason,
        TranscriptItem,
    };

    use super::{ForkError, cut_events};
    use dirigent_protocol::api::ForkAnchor;

    fn user(id: &str, text: &str) -> SessionEventKind {
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new(id),
            text: text.to_owned(),
            attachments: Vec::new(),
        })
    }

    fn chunk(id: &str, text: &str) -> SessionEventKind {
        SessionEventKind::AgentMessageChunk { id: MessageId::new(id), text: text.to_owned() }
    }

    fn ended() -> SessionEventKind {
        SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }
    }

    fn after(id: &str) -> ForkAnchor {
        ForkAnchor::AfterReply { message_id: MessageId::new(id) }
    }

    fn before(id: &str) -> ForkAnchor {
        ForkAnchor::BeforeMessage { message_id: MessageId::new(id) }
    }

    /// Two turns with chunks, a permission exchange, and a state change in the middle of turn two.
    fn two_turns() -> Vec<SessionEventKind> {
        vec![
            SessionEventKind::StateChanged(SessionState::Running),
            user("u1", "one"),
            chunk("a1", "re"),
            chunk("a1", "ply"),
            ended(),
            user("u2", "two"),
            chunk("a2", "second"),
            SessionEventKind::PermissionResolved {
                id: PermissionRequestId::new("p1"),
                resolution: PermissionResolution::Selected { option_id: "allow".to_owned() },
            },
            SessionEventKind::StateChanged(SessionState::Idle),
            ended(),
        ]
    }

    #[test]
    fn after_reply_keeps_chunks_up_to_the_turn_end_inclusive() {
        let events = two_turns();
        let cut = cut_events(&events, &after("a1")).expect("cut");
        assert_eq!(cut.events, events[1..=4].to_vec(), "user, both chunks and the turn end; no state change");
        assert_eq!(cut.prefill, None);
    }

    #[test]
    fn after_reply_of_the_second_turn_keeps_the_permission_and_drops_the_later_state() {
        let events = two_turns();
        let cut = cut_events(&events, &after("a2")).expect("cut");
        assert_eq!(
            cut.events,
            events[1..=9]
                .iter()
                .filter(|k| !matches!(k, SessionEventKind::StateChanged(_)))
                .cloned()
                .collect::<Vec<_>>()
        );
        assert!(!cut.events.iter().any(|k| matches!(k, SessionEventKind::StateChanged(_))));
        assert!(cut.events.iter().any(|k| matches!(k, SessionEventKind::PermissionResolved { .. })));
    }

    #[test]
    fn after_reply_without_a_turn_end_is_a_conflict() {
        let events = vec![user("u1", "one"), chunk("a1", "partial")];
        assert_eq!(cut_events(&events, &after("a1")), Err(ForkError::TurnRunning));
    }

    #[test]
    fn before_message_keeps_only_earlier_events_and_prefills() {
        let events = two_turns();
        let cut = cut_events(&events, &before("u2")).expect("cut");
        assert_eq!(cut.events, events[1..5].to_vec(), "turn one only; the state change is never copied");
        assert_eq!(cut.prefill.as_deref(), Some("two"));
    }

    #[test]
    fn before_the_first_message_gives_no_events() {
        let events = two_turns();
        let cut = cut_events(&events, &before("u1")).expect("cut");
        assert!(cut.events.is_empty(), "the state change before the first message is not copied");
        assert_eq!(cut.prefill.as_deref(), Some("one"));
    }

    #[test]
    fn unknown_id_is_not_found_and_wrong_kind_is_bad_request() {
        let events = two_turns();
        assert_eq!(cut_events(&events, &after("nope")), Err(ForkError::UnknownMessage));
        assert_eq!(cut_events(&events, &after("u1")), Err(ForkError::WrongKind));
        assert_eq!(cut_events(&events, &before("a1")), Err(ForkError::WrongKind));
    }
}
