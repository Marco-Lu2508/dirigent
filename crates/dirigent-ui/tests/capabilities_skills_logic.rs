//! Dir8 acceptance tests: the pure logic of the skill packs section, run natively. The logic module is included
//! by path, as `assistants_view.rs` does. The Leptos view is wasm32-only and not executed here.
#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/capabilities/skills_logic.rs"]
mod logic;

use logic::{
    SkillDraftError, adopt_body, backup_message, delete_confirm_body, delete_confirm_title, install_body,
    pack_backup_path, pack_path, parse_file_lines,
};

#[test]
fn an_install_body_omits_a_blank_agent_and_keeps_a_chosen_one() {
    let body = install_body(" /srv/packs/demo ", "  ").expect("valid install");
    assert_eq!(body.path, "/srv/packs/demo");
    assert_eq!(body.agent, None);
    assert_eq!(
        serde_json::to_value(&body).expect("serializes"),
        serde_json::json!({ "path": "/srv/packs/demo" }),
        "a blank agent is omitted so the manifest agent applies"
    );

    let body = install_body("/srv/packs/demo", "hermes").expect("valid install");
    assert_eq!(body.agent.as_deref(), Some("hermes"));

    assert_eq!(install_body("   ", "hermes"), Err(SkillDraftError::InstallPathEmpty));
}

#[test]
fn an_adopt_body_carries_the_parsed_file_lines() {
    let body = adopt_body("hermes", "demo", "1.2.0", " skills/demo/SKILL.md \n\nskills/demo/tool.py\n")
        .expect("valid adopt");
    assert_eq!(body.agent, "hermes");
    assert_eq!(body.name, "demo");
    assert_eq!(body.version, "1.2.0");
    assert_eq!(body.files, vec!["skills/demo/SKILL.md".to_owned(), "skills/demo/tool.py".to_owned()]);
}

#[test]
fn adopt_refuses_each_missing_field_in_order() {
    assert_eq!(adopt_body("", "demo", "1", "a.md"), Err(SkillDraftError::AdoptAgentMissing));
    assert_eq!(adopt_body("hermes", " ", "1", "a.md"), Err(SkillDraftError::AdoptNameEmpty));
    assert_eq!(adopt_body("hermes", "demo", "", "a.md"), Err(SkillDraftError::AdoptVersionEmpty));
    assert_eq!(adopt_body("hermes", "demo", "1", " \n\n"), Err(SkillDraftError::AdoptFilesEmpty));
}

#[test]
fn file_lines_trim_and_drop_blanks() {
    assert_eq!(parse_file_lines(" a.md \n\nb.md"), vec!["a.md".to_owned(), "b.md".to_owned()]);
    assert_eq!(parse_file_lines("\n  \n"), Vec::<String>::new());
}

#[test]
fn dialog_and_feedback_texts_are_stable() {
    assert_eq!(delete_confirm_title("demo-pack"), "Remove skill pack demo-pack?");
    assert!(delete_confirm_body().contains("files the pack installed"));
    assert_eq!(backup_message("demo.tar"), "Backup written: demo.tar");
}

#[test]
fn route_paths_fill_the_pack_id() {
    assert_eq!(pack_path("hermes:demo"), "/api/v1/skills/packs/hermes:demo");
    assert_eq!(pack_backup_path("hermes:demo"), "/api/v1/skills/packs/hermes:demo/backup");
}
