//! Acceptance tests of GIT15 that need no repository: answer cleanup and instruction handling.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dirigent_git::message::{MessageInput, build_message_prompt, clean_message};

#[test]
fn clean_message_strips_fence_quotes_and_blank_runs() {
    assert_eq!(clean_message("```\nAdd parser\n\nBody line.\n```"), "Add parser\n\nBody line.");
    assert_eq!(clean_message("```text\nAdd parser\n```"), "Add parser");
    assert_eq!(clean_message("\"Add parser\""), "Add parser");
    assert_eq!(clean_message("Subject\n\n\n\nBody"), "Subject\n\nBody");
    assert_eq!(clean_message("Commit message: Add parser"), "Add parser");
}

#[test]
fn instructions_are_capped_and_control_characters_replaced() {
    let long = "a".repeat(2001);
    let input = MessageInput { branch: None, files: &[], recent_subjects: &[], instructions: &long };
    let prompt = build_message_prompt(&input);
    assert!(prompt.text.contains(&"a".repeat(2000)));
    assert!(!prompt.text.contains(&"a".repeat(2001)), "instructions must stop at 2,000 characters");

    let control = "line1\tline2\u{7}x\nend";
    let input = MessageInput { branch: None, files: &[], recent_subjects: &[], instructions: control };
    let prompt = build_message_prompt(&input);
    assert!(prompt.text.contains("line1 line2 x end"));
    assert!(!prompt.text.contains('\t'));
    assert!(!prompt.text.contains('\u{7}'));
}
