//! Acceptance tests 3 and 4 of GIT0 (P2 plan part 3, section 5.3): the `git` settings section is compatible with
//! documents written before it existed, and `Settings::validate` enforces the git ranges.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{GitAuthor, GitSettings, Settings};
use serde_json::{Value, json};

// Test 3: a document without `git` decodes with the defaults; the default document serialises with a `git` section.
#[test]
fn settings_without_git_key_take_the_git_defaults() {
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    value.as_object_mut().unwrap().remove("git");
    let settings: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(settings.git, GitSettings::default());
}

#[test]
fn default_settings_serialise_a_git_section() {
    let value = serde_json::to_value(Settings::default()).unwrap();
    let git = value.get("git").expect("git section");
    assert!(git.is_object());
    assert_eq!(git.get("context_lines"), Some(&json!(3)));
    assert_eq!(git.get("view"), Some(&json!("split")));
}

// Test 4: the validation rules of part 3 section 5.3.
#[test]
fn validate_accepts_the_defaults() {
    assert!(Settings::default().validate().is_ok());
}

#[test]
fn validate_rejects_context_lines_above_twenty() {
    let error = Settings::default()
        .apply_patch(&json!({"git": {"context_lines": 21}}))
        .expect_err("21 context lines must be refused");
    assert!(error.to_string().contains("git.context_lines"), "{error}");
}

#[test]
fn validate_accepts_context_line_boundaries() {
    for lines in [0, 20] {
        let patched = Settings::default().apply_patch(&json!({"git": {"context_lines": lines}}));
        assert!(patched.is_ok(), "context_lines {lines} must be accepted");
    }
}

#[test]
fn validate_rejects_instructions_of_two_thousand_and_one_characters() {
    let text = "a".repeat(2_001);
    let error = Settings::default()
        .apply_patch(&json!({"git": {"commit_message_instructions": text}}))
        .expect_err("2001 characters must be refused");
    assert!(error.to_string().contains("commit_message_instructions"), "{error}");
}

#[test]
fn validate_accepts_instructions_of_two_thousand_characters() {
    let text = "a".repeat(2_000);
    assert!(Settings::default().apply_patch(&json!({"git": {"commit_message_instructions": text}})).is_ok());
}

#[test]
fn validate_rejects_an_email_with_angle_brackets() {
    let author = GitAuthor { name: "A".to_owned(), email: "a<b>@c".to_owned() };
    let patch: Value = json!({"git": {"author": author}});
    let error = Settings::default().apply_patch(&patch).expect_err("angle brackets must be refused");
    assert!(error.to_string().contains("git.author.email"), "{error}");
}
