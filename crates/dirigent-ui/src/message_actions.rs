//! Actions under each message: "Fork from here" on agent replies and "Edit from here" on user messages.
//! The anchor rules and the button model are pure functions; the component only draws them.

use dirigent_protocol::api::ForkAnchor;
use dirigent_types::TranscriptItem;
use leptos::prelude::*;

use crate::act_fork::fork_from_message;
use crate::app::Ctx;

/// Shown on a disabled fork button while the agent is still writing the reply.
pub const WAIT_REASON: &str = "Wait for the reply to finish.";

/// Which kind of message the action row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    /// A reply the agent wrote.
    Agent,
    /// A prompt the user sent.
    User,
}

/// Where a fork of the message at `index` starts, or `None` when the message cannot anchor one.
///
/// An agent message anchors `AfterReply` only when a `TurnEnded` follows it (the turn is over). A user message
/// anchors `BeforeMessage`. Tool calls, plans, notices and every other item anchor nothing.
#[must_use]
pub fn fork_anchor_for(items: &[TranscriptItem], index: usize) -> Option<ForkAnchor> {
    match items.get(index)? {
        TranscriptItem::UserMessage { id, .. } => Some(ForkAnchor::BeforeMessage { message_id: id.clone() }),
        TranscriptItem::AgentMessage { id, .. } => {
            let turn_over =
                items[index + 1..].iter().any(|item| matches!(item, TranscriptItem::TurnEnded { .. }));
            turn_over.then(|| ForkAnchor::AfterReply { message_id: id.clone() })
        }
        _ => None,
    }
}

/// What the fork button of one message looks like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkButton {
    /// Button text.
    pub label: &'static str,
    /// Whether a click can start a fork.
    pub enabled: bool,
    /// Why the button is disabled; `None` when enabled.
    pub reason: Option<&'static str>,
}

/// The button for a message. An agent reply without an anchor is still running, so its button is disabled.
#[must_use]
pub fn fork_button(role: MessageRole, anchor: Option<&ForkAnchor>) -> ForkButton {
    let label = match role {
        MessageRole::Agent => "Fork from here",
        MessageRole::User => "Edit from here",
    };
    match (anchor, role) {
        (Some(_), _) => ForkButton { label, enabled: true, reason: None },
        (None, MessageRole::Agent) => ForkButton { label, enabled: false, reason: Some(WAIT_REASON) },
        // A user message always has an anchor; this arm only keeps the match total.
        (None, MessageRole::User) => ForkButton { label, enabled: false, reason: None },
    }
}

/// Action row under a message. Hidden until the message is hovered or has keyboard focus (see `fork.css`).
#[component]
pub fn MessageActions(ctx: Ctx, role: MessageRole, anchor: Option<ForkAnchor>) -> impl IntoView {
    let model = fork_button(role, anchor.as_ref());
    let on_click = move |_| {
        if let Some(anchor) = anchor.clone() {
            fork_from_message(ctx, anchor);
        }
    };
    view! {
        <div class="message-actions">
            <button type="button" class="btn btn-quiet" disabled=!model.enabled title=model.reason on:click=on_click>
                {model.label}
            </button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolKind};

    use super::*;

    fn agent(id: &str) -> TranscriptItem {
        TranscriptItem::AgentMessage { id: MessageId::new(id), text: "answer".into() }
    }

    fn user(id: &str) -> TranscriptItem {
        TranscriptItem::UserMessage { id: MessageId::new(id), text: "question".into(), attachments: vec![] }
    }

    fn ended() -> TranscriptItem {
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn }
    }

    fn tool() -> TranscriptItem {
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("t1"),
            title: "read".into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![],
            locations: vec![],
            raw_input: None,
        })
    }

    #[test]
    fn finished_reply_anchors_after_reply() {
        let items = [user("u1"), agent("a1"), ended()];
        assert_eq!(
            fork_anchor_for(&items, 1),
            Some(ForkAnchor::AfterReply { message_id: MessageId::new("a1") })
        );
    }

    #[test]
    fn running_reply_anchors_nothing() {
        let items = [user("u1"), agent("a1")];
        assert_eq!(fork_anchor_for(&items, 1), None);
    }

    #[test]
    fn last_reply_without_turn_ended_anchors_nothing() {
        let items = [user("u1"), agent("a1"), user("u2"), agent("a2")];
        assert_eq!(fork_anchor_for(&items, 3), None);
    }

    #[test]
    fn user_message_anchors_before_message() {
        let items = [user("u1"), agent("a1"), ended()];
        assert_eq!(
            fork_anchor_for(&items, 0),
            Some(ForkAnchor::BeforeMessage { message_id: MessageId::new("u1") })
        );
    }

    #[test]
    fn tool_call_and_plan_anchor_nothing() {
        let items = [user("u1"), tool(), TranscriptItem::Plan { entries: vec![] }, ended()];
        assert_eq!(fork_anchor_for(&items, 1), None);
        assert_eq!(fork_anchor_for(&items, 2), None);
    }

    #[test]
    fn out_of_range_index_anchors_nothing() {
        assert_eq!(fork_anchor_for(&[user("u1")], 5), None);
    }

    #[test]
    fn running_reply_button_is_disabled_with_reason() {
        let button = fork_button(MessageRole::Agent, None);
        assert_eq!(button.label, "Fork from here");
        assert!(!button.enabled);
        assert_eq!(button.reason, Some("Wait for the reply to finish."));
    }

    #[test]
    fn finished_reply_and_user_message_buttons_are_enabled() {
        let reply = ForkAnchor::AfterReply { message_id: MessageId::new("a1") };
        let button = fork_button(MessageRole::Agent, Some(&reply));
        assert!(button.enabled);
        assert_eq!(button.reason, None);

        let prompt = ForkAnchor::BeforeMessage { message_id: MessageId::new("u1") };
        let button = fork_button(MessageRole::User, Some(&prompt));
        assert_eq!(button.label, "Edit from here");
        assert!(button.enabled);
    }
}
