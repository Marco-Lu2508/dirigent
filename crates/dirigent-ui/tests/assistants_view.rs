//! Dir7 acceptance tests: the pure logic of the personal assistants section, run natively. The logic module is
//! included by path, as `personal_view.rs` does. The Leptos view is wasm32-only and not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/personal/assistants_logic.rs"]
mod logic;

use dirigent_protocol::api::PersonalAssistant;
use dirigent_types::AgentId;
use logic::{
    ASSISTANT_NAME_MAX_CHARS, AssistantDraft, AssistantError, agent_choices, empty_text, parse_options,
    upsert_body,
};

fn draft() -> AssistantDraft {
    AssistantDraft {
        name: "Reviewer".to_owned(),
        agent_id: "mock".to_owned(),
        options_text: "{\"model\": \"small\"}".to_owned(),
        standing_instructions: "Be strict.".to_owned(),
    }
}

fn assistant() -> PersonalAssistant {
    PersonalAssistant {
        id: "assistant-1".to_owned(),
        name: "Reviewer".to_owned(),
        agent_id: AgentId::new("mock"),
        options: Some(serde_json::json!({ "model": "small" })),
        standing_instructions: Some("Be strict.".to_owned()),
    }
}

#[test]
fn create_body_carries_no_id_and_parsed_options() {
    let body = upsert_body(None, &draft()).expect("valid draft");
    assert_eq!(body.id, None);
    assert_eq!(body.name, "Reviewer");
    assert_eq!(body.agent_id, AgentId::new("mock"));
    assert_eq!(body.options, Some(serde_json::json!({ "model": "small" })));
    assert_eq!(body.standing_instructions.as_deref(), Some("Be strict."));
}

#[test]
fn edit_body_carries_the_stored_id() {
    let body = upsert_body(Some("assistant-1"), &draft()).expect("valid draft");
    assert_eq!(body.id.as_deref(), Some("assistant-1"));
    // An empty-string id is a create, matching the server's filter.
    let body = upsert_body(Some(""), &draft()).expect("valid draft");
    assert_eq!(body.id, None);
}

#[test]
fn empty_options_and_instructions_become_none() {
    let mut d = draft();
    d.options_text = "  ".to_owned();
    d.standing_instructions = "  ".to_owned();
    let body = upsert_body(None, &d).expect("valid draft");
    assert_eq!(body.options, None);
    assert_eq!(body.standing_instructions, None);
}

#[test]
fn name_rules_mirror_the_server() {
    let mut d = draft();
    d.name = "  ".to_owned();
    assert_eq!(upsert_body(None, &d), Err(AssistantError::NameEmpty));
    d.name = "x".repeat(ASSISTANT_NAME_MAX_CHARS + 1);
    assert!(matches!(upsert_body(None, &d), Err(AssistantError::NameTooLong)));
    d.name = format!(" {} ", "x".repeat(ASSISTANT_NAME_MAX_CHARS));
    assert!(upsert_body(None, &d).is_ok(), "trimmed length is what counts");
}

#[test]
fn missing_agent_is_refused() {
    let mut d = draft();
    d.agent_id = String::new();
    assert_eq!(upsert_body(None, &d), Err(AssistantError::AgentMissing));
}

#[test]
fn broken_options_json_is_reported_inline() {
    let mut d = draft();
    d.options_text = "{not json".to_owned();
    match upsert_body(None, &d) {
        Err(AssistantError::OptionsJson(detail)) => {
            assert!(!detail.is_empty(), "the parser detail reaches the form");
            assert_eq!(d.options_text, "{not json");
        }
        other => panic!("expected OptionsJson, got {other:?}"),
    }
    assert_eq!(parse_options(""), Ok(None));
    assert_eq!(parse_options("  \n "), Ok(None));
    assert_eq!(parse_options("[1, 2]"), Ok(Some(serde_json::json!([1, 2]))));
}

#[test]
fn draft_from_assistant_round_trips() {
    let d = AssistantDraft::from_assistant(&assistant());
    assert_eq!(d.name, "Reviewer");
    assert_eq!(d.agent_id, "mock");
    assert_eq!(d.standing_instructions, "Be strict.");
    let body = upsert_body(Some("assistant-1"), &d).expect("stored assistant is a valid draft");
    assert_eq!(body.options, Some(serde_json::json!({ "model": "small" })));

    let bare = PersonalAssistant { options: None, standing_instructions: None, ..assistant() };
    let d = AssistantDraft::from_assistant(&bare);
    assert_eq!(d.options_text, "");
    assert_eq!(d.standing_instructions, "");
}

#[test]
fn agent_choices_put_available_first_and_mark_the_rest() {
    let choices = agent_choices([("b", "Beta", false), ("a", "Alpha", true), ("c", "Gamma", true)]);
    assert_eq!(
        choices,
        vec![
            ("a".to_owned(), "Alpha".to_owned()),
            ("c".to_owned(), "Gamma".to_owned()),
            ("b".to_owned(), "Beta (unavailable)".to_owned()),
        ]
    );
    assert_eq!(agent_choices([] as [(&str, &str, bool); 0]), Vec::<(String, String)>::new());
}

#[test]
fn empty_text_is_honest_about_the_empty_list() {
    assert!(empty_text().contains("No personal assistants yet"));
}
