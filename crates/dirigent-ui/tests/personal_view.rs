//! `CS13b` acceptance tests: the pure logic of the personal pane, run natively. The logic module is included by path,
//! as `schedules_view.rs` does. DOM and service-worker code is only compiled for wasm32, not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/personal/logic.rs"]
mod logic;

use dirigent_protocol::api::{PersonalTimelineResponse, TimelineEntryBody};
use logic::{
    AUTH_CHARS, HandOffError, PERSONA_MAX_CHARS, PermissionAnswer, PersonaDraft, PersonaError, PushAction,
    PushState, SubscriptionError, TimelineState, after_permission, after_subscribe, brain_choices,
    create_body, decode_base64url, handoff_request, toggle_action, update_body, validate_persona,
    validate_subscription,
};

fn draft() -> PersonaDraft {
    PersonaDraft {
        name: "helper".to_owned(),
        persona: "Calm and brief.".to_owned(),
        rules: "Answer in English.\nNo emoji.".to_owned(),
        brain_agent_id: "agent-a".to_owned(),
        brain_profile: String::new(),
    }
}

fn entry(seq: i64) -> TimelineEntryBody {
    TimelineEntryBody {
        id: format!("row-{seq}"),
        agent_id: "agent-a".to_owned(),
        seq,
        kind: "message".to_owned(),
        body: format!("entry {seq}"),
        created_at_ms: seq * 1000,
    }
}

fn page(seqs: &[i64], next: Option<i64>) -> PersonalTimelineResponse {
    PersonalTimelineResponse { entries: seqs.iter().copied().map(entry).collect(), next_cursor: next }
}

// Acceptance 4: the hand-off dialog offers only `Conversation`; a `Task` target is refused (Q2).
#[test]
fn handoff_offers_conversation_only() {
    assert_eq!(logic::HANDOFF_OPTIONS, &["conversation"]);
    assert_eq!(handoff_request("task", "agent-a", "/tmp/project", ""), Err(HandOffError::UnknownTarget));
    assert!(handoff_request("conversation", "agent-a", "/tmp/project", "").is_ok());
}

// Acceptance 5: a denied toggle does nothing: no permission request and no subscription call.
#[test]
fn denied_toggle_does_nothing() {
    assert_eq!(toggle_action(PushState::Denied), PushAction::None);
    assert_eq!(toggle_action(PushState::Unsupported), PushAction::None);
}

#[test]
fn permission_is_requested_only_from_default() {
    assert_eq!(toggle_action(PushState::Default), PushAction::RequestPermission);
    assert_eq!(toggle_action(PushState::Granted), PushAction::Subscribe);
    assert_eq!(toggle_action(PushState::Subscribed), PushAction::Unsubscribe);
}

#[test]
fn permission_answers_drive_the_state_machine() {
    assert_eq!(after_permission(PermissionAnswer::Granted), PushState::Granted);
    assert_eq!(after_permission(PermissionAnswer::Denied), PushState::Denied);
    assert_eq!(after_permission(PermissionAnswer::Dismissed), PushState::Default);
    assert_eq!(after_subscribe(true), PushState::Subscribed);
    assert_eq!(after_subscribe(false), PushState::Granted);
}

#[test]
fn persona_limits_mirror_the_server() {
    let mut d = draft();
    assert_eq!(validate_persona(&d, true), Ok(()));
    d.persona = "x".repeat(PERSONA_MAX_CHARS + 1);
    assert_eq!(validate_persona(&d, true), Err(PersonaError::Persona));
    d = draft();
    d.name = String::new();
    assert_eq!(validate_persona(&d, true), Err(PersonaError::Name));
    assert_eq!(validate_persona(&d, false), Ok(()), "the name is checked on create only");
    d = draft();
    d.rules = (0..51).map(|_| "rule").collect::<Vec<_>>().join("\n");
    assert_eq!(validate_persona(&d, false), Err(PersonaError::RuleLines));
}

#[test]
fn update_body_carries_brain_and_empty_profile_as_none() {
    let body = update_body("agent-id-1", &draft());
    assert_eq!(body.id, "agent-id-1");
    assert_eq!(body.brain.agent_id, "agent-a");
    assert_eq!(body.brain.profile, None);
}

#[test]
fn brain_choices_skip_unavailable_agents() {
    let choices = brain_choices([("agent-a", true), ("agent-b", false), ("agent-c", true)]);
    assert_eq!(choices, vec!["agent-a".to_owned(), "agent-c".to_owned()]);
}

#[test]
fn timeline_pages_by_cursor_without_duplicates() {
    let mut state = TimelineState::default();
    assert!(state.start());
    assert_eq!(
        state.next_page_url("agent-a").as_deref(),
        Some("/api/v1/personal/timeline?agent=agent-a&limit=50")
    );
    state.apply_page(page(&[1, 2], Some(2)));
    assert!(!state.loading);
    assert_eq!(state.next_cursor, Some(2));
    assert!(state.next_page_url("agent-a").unwrap().ends_with("&cursor=2"));
    // A repeated page with an old seq must not duplicate rows.
    assert!(state.start());
    state.apply_page(page(&[2, 3], None));
    assert_eq!(state.entries.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert!(state.exhausted);
    assert!(state.next_page_url("agent-a").is_none());
}

#[test]
fn timeline_does_not_start_a_second_request_while_loading() {
    let mut state = TimelineState::default();
    assert!(state.start());
    assert!(!state.start());
    state.fail();
    assert!(state.start(), "a failed page can be retried");
}

#[test]
fn timeline_agent_id_is_query_encoded() {
    let state = TimelineState::default();
    let url = state.next_page_url("a&b=c").unwrap();
    assert!(url.contains("agent=a%26b%3Dc"));
}

#[test]
fn subscription_needs_https_and_bounded_keys() {
    let good_key = "A".repeat(40);
    let good_auth = "B".repeat(AUTH_CHARS.0);
    assert!(validate_subscription("https://push.example.test/abc", &good_key, &good_auth).is_ok());
    assert_eq!(
        validate_subscription("http://push.example.test/abc", &good_key, &good_auth),
        Err(SubscriptionError::Endpoint)
    );
    assert_eq!(
        validate_subscription("https://push.example.test/a b", &good_key, &good_auth),
        Err(SubscriptionError::Endpoint)
    );
    assert_eq!(
        validate_subscription("https://push.example.test/abc", "short", &good_auth),
        Err(SubscriptionError::P256dh)
    );
    assert_eq!(
        validate_subscription("https://push.example.test/abc", &good_key, "A+/="),
        Err(SubscriptionError::Auth)
    );
}

#[test]
fn base64url_decodes_known_bytes() {
    assert_eq!(decode_base64url("TWFu"), Some(b"Man".to_vec()));
    assert_eq!(decode_base64url("TWE"), Some(b"Ma".to_vec()));
    assert_eq!(decode_base64url("TW+a"), None);
}

#[test]
fn create_body_carries_name_persona_rules_and_brain() {
    let mut draft = draft();
    draft.name = "  helper  ".into();
    draft.brain_profile = "  ".into();
    let body = create_body(&draft);
    assert_eq!(body.name, "helper", "the display name is trimmed");
    assert_eq!(body.persona, draft.persona);
    assert_eq!(body.rules, draft.rules);
    assert_eq!(body.brain.agent_id, "agent-a");
    assert_eq!(body.brain.profile, None, "an empty profile stays unset");
    // The create form validates the name; the edit form does not.
    assert!(validate_persona(&draft, true).is_ok());
    let nameless = PersonaDraft { name: String::new(), ..draft.clone() };
    assert_eq!(validate_persona(&nameless, true), Err(PersonaError::Name));
    assert!(validate_persona(&nameless, false).is_ok());
}
