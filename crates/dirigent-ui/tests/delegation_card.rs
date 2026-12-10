//! CO11 acceptance tests 4 to 7: delegation cards and the halt banner, pure state included by path.
#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/delegation.rs"]
mod delegation;
#[path = "../src/halt_banner.rs"]
mod halt_banner;

use delegation::DelegationsState;
use dirigent_types::{DelegationId, DelegationProgress, OrchEvent, SessionState};
use halt_banner::{HaltState, UiRole, banner};

fn progress(turns: u32, at: i64, excerpt: Option<&str>) -> OrchEvent {
    OrchEvent::DelegationProgress {
        delegation: DelegationId::new("d1"),
        progress: DelegationProgress {
            status: SessionState::Running,
            turns,
            last_message_excerpt: excerpt.map(str::to_owned),
            updated_at_ms: at,
        },
    }
}

fn card_turns(state: &DelegationsState) -> u32 {
    state.card(&DelegationId::new("d1")).expect("card").turns
}

#[test]
fn turns_follow_the_events_in_order() {
    let mut state = DelegationsState::default();
    for (turns, at) in [(1, 10), (2, 20), (3, 30)] {
        state.apply(&progress(turns, at, None));
        assert_eq!(card_turns(&state), turns);
    }
}

#[test]
fn an_out_of_order_event_never_lowers_the_turns() {
    let mut state = DelegationsState::default();
    state.apply(&progress(3, 30, Some("three")));
    state.apply(&progress(2, 40, Some("two")));
    let card = state.card(&DelegationId::new("d1")).expect("card");
    assert_eq!(card.turns, 3);
    assert_eq!(card.excerpt.as_deref(), Some("three"));
    // The same turn count with an older timestamp is stale too; a newer one updates the excerpt.
    state.apply(&progress(3, 10, Some("old")));
    assert_eq!(state.card(&DelegationId::new("d1")).expect("card").excerpt.as_deref(), Some("three"));
    state.apply(&progress(3, 50, Some("new")));
    assert_eq!(state.card(&DelegationId::new("d1")).expect("card").excerpt.as_deref(), Some("new"));
}

#[test]
fn a_240_character_excerpt_is_shown_verbatim() {
    let text: String = "ä<b>&".chars().cycle().take(240).collect();
    assert_eq!(text.chars().count(), 240);
    let mut state = DelegationsState::default();
    state.apply(&progress(1, 1, Some(&text)));
    let view = state.card(&DelegationId::new("d1")).expect("card").view();
    assert_eq!(view.excerpt.as_deref(), Some(text.as_str()));
}

#[test]
fn an_ended_delegation_is_not_live() {
    let mut state = DelegationsState::default();
    state.apply(&progress(1, 1, None));
    assert_eq!(state.live().count(), 1);
    let closed = OrchEvent::DelegationProgress {
        delegation: DelegationId::new("d1"),
        progress: DelegationProgress {
            status: SessionState::Closed,
            turns: 2,
            last_message_excerpt: None,
            updated_at_ms: 2,
        },
    };
    state.apply(&closed);
    assert_eq!(state.live().count(), 0);
}

#[test]
fn the_banner_shows_while_engaged_and_only_the_user_can_release() {
    let mut halt = HaltState::default();
    assert_eq!(banner(halt, Some(UiRole::User)), None);
    halt.apply(&OrchEvent::Halted { engaged: true });
    // The banner view does not depend on the route: it is built from the state alone.
    let view = banner(halt, Some(UiRole::User)).expect("banner");
    assert!(view.can_release);
    let unknown = banner(halt, None).expect("banner for an unknown role");
    assert!(!unknown.can_release);
}

#[test]
fn releasing_the_halt_hides_the_banner() {
    let mut halt = HaltState::default();
    halt.apply(&OrchEvent::Halted { engaged: true });
    halt.apply(&OrchEvent::Halted { engaged: false });
    assert_eq!(banner(halt, Some(UiRole::User)), None);
}

#[test]
fn the_card_view_carries_the_delegation_id_for_the_stop_button() {
    let mut state = DelegationsState::default();
    state.apply(&progress(1, 1, None));
    let view = state.card(&DelegationId::new("d1")).expect("card").view();
    assert_eq!(view.id, DelegationId::new("d1"));
    assert!(!view.finished);
    assert_eq!(delegation::stop_path(&view.id), "/api/v1/delegations/d1/stop");
}

#[test]
fn a_start_request_names_the_parent_the_target_and_the_instruction() {
    let request = delegation::start_request(
        &dirigent_types::SessionId::new("parent-1"),
        dirigent_types::AgentId::new("demo"),
        "  review the diff  ",
    )
    .expect("valid start");
    assert_eq!(request.parent.as_str(), "parent-1");
    assert_eq!(request.target.agent.as_str(), "demo");
    assert_eq!(request.target.profile, None);
    assert_eq!(request.prompt, "review the diff");
    assert_eq!(request.ask, dirigent_types::AskPolicy::FailClosed);
    assert_eq!(request.sandbox, dirigent_types::SandboxPolicy::Required);

    let blank = delegation::start_request(
        &dirigent_types::SessionId::new("p"),
        dirigent_types::AgentId::new("demo"),
        "  ",
    );
    assert_eq!(blank, Err("Enter an instruction for the child session."));
}
