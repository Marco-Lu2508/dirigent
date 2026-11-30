//! CV-01 acceptance tests 5 to 7: chord grammar, shortcut collisions and the settings merge patch.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{Chord, Settings, ShortcutError, ShortcutSettings};
use serde_json::json;

const MIB: u64 = 1024 * 1024;

fn patch_error(settings: &Settings, patch: &serde_json::Value) -> String {
    settings.apply_patch(patch).expect_err("patch should be refused").to_string()
}

// Test 5: twelve valid and eight invalid chords, canonical spellings, Mod and Ctrl stay distinct.
#[test]
fn chords_parse_and_canonicalise() {
    let valid = [
        ("Enter", "Enter"),
        ("Mod+Enter", "Mod+Enter"),
        ("ctrl+enter", "Ctrl+Enter"),
        ("Shift+Enter", "Shift+Enter"),
        ("Cmd+Shift+z", "Shift+Meta+z"),
        ("Option+Escape", "Alt+Escape"),
        ("Control+Tab", "Ctrl+Tab"),
        ("F1", "F1"),
        ("f12", "F12"),
        ("mod + PageDown", "Mod+PageDown"),
        ("Alt+ArrowUp", "Alt+ArrowUp"),
        ("Shift+Space", "Shift+Space"),
    ];
    assert_eq!(valid.len(), 12);
    for (text, canonical) in valid {
        let chord = Chord::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(chord.canonical(), canonical, "canonical form of {text}");
        // The canonical spelling parses back to the same chord.
        assert_eq!(Chord::parse(&chord.canonical()).unwrap(), chord, "round trip of {text}");
    }

    let invalid = ["", "+", "Mod+", "Hyper+Enter", "Mod+Mod+Enter", "Enter+Mod", "F13", "Ctrl+ab"];
    assert_eq!(invalid.len(), 8);
    for text in invalid {
        let error = Chord::parse(text).expect_err(text);
        assert_eq!(error, ShortcutError::Invalid(text.to_owned()), "error for {text:?}");
    }

    let mod_enter = Chord::parse("Mod+Enter").unwrap();
    let ctrl_enter = Chord::parse("Ctrl+Enter").unwrap();
    assert_ne!(mod_enter, ctrl_enter);
    assert_ne!(mod_enter.canonical(), ctrl_enter.canonical());
}

// Test 6: shortcut collisions and the error that names a bad chord.
#[test]
fn shortcut_validation_rejects_collisions() {
    ShortcutSettings::default().validate().expect("defaults pass");

    let swapped = ShortcutSettings {
        queue: "Mod+Enter".to_owned(),
        steer: "Enter".to_owned(),
        ..ShortcutSettings::default()
    };
    swapped.validate().expect("queue and steer swapped pass");

    let steer_is_enter = ShortcutSettings { steer: "Enter".to_owned(), ..ShortcutSettings::default() };
    let conflict = steer_is_enter.validate().expect_err("steer = Enter collides with queue");
    assert!(matches!(conflict, ShortcutError::Conflict(_)), "{conflict}");
    assert!(conflict.to_string().contains("steer"), "{conflict}");

    let send_is_newline = ShortcutSettings { send: "Shift+Enter".to_owned(), ..ShortcutSettings::default() };
    let conflict = send_is_newline.validate().expect_err("send = newline collides");
    assert!(matches!(conflict, ShortcutError::Conflict(_)), "{conflict}");

    let bad = ShortcutSettings { send: "Hyper+Enter".to_owned(), ..ShortcutSettings::default() };
    let error = bad.validate().expect_err("bad chord");
    assert_eq!(error, ShortcutError::Invalid("Hyper+Enter".to_owned()));
    assert!(error.to_string().contains("Hyper+Enter"), "{error}");
}

// Test 7: merge patch semantics, validation with exact paths, and the receiver unchanged after a failure.
#[test]
fn settings_patch_merges_resets_and_validates() {
    let base = Settings::default();

    let merged = base.apply_patch(&json!({ "conversation": { "auto_title": false } })).expect("nested merge");
    assert!(!merged.conversation.auto_title);
    assert_eq!(merged.conversation.fork_replay_max_chars, 60_000);
    assert_eq!(merged.attachments, base.attachments);

    let raised =
        base.apply_patch(&json!({ "conversation": { "fork_replay_max_chars": 100_000 } })).expect("raise");
    let reset = raised
        .apply_patch(&json!({ "conversation": { "fork_replay_max_chars": null } }))
        .expect("null resets");
    assert_eq!(reset.conversation.fork_replay_max_chars, 60_000);

    let message = patch_error(&base, &json!({ "general": { "bogus": 1 } }));
    assert!(message.contains("general.bogus"), "{message}");

    let message = patch_error(&base, &json!({ "conversation": { "auto_title": "yes" } }));
    assert!(message.contains("conversation.auto_title"), "{message}");

    let message = patch_error(&base, &json!([1, 2]));
    assert!(message.contains("JSON object"), "{message}");

    let message = patch_error(&base, &json!({ "shortcuts": { "steer": "Enter" } }));
    assert!(message.contains("steer"), "{message}");

    let message = patch_error(&base, &json!({ "general": { "project_roots": ["relative/dir"] } }));
    assert!(message.contains("project_roots[0]"), "{message}");
    base.apply_patch(&json!({ "general": { "project_roots": ["/srv/projects"] } }))
        .expect("absolute root passes");
}

#[test]
fn settings_ranges_hold_at_both_boundaries() {
    let base = Settings::default();
    let check = |patch: serde_json::Value| base.apply_patch(&patch);

    for ok in [1_000, 500_000] {
        check(json!({ "conversation": { "fork_replay_max_chars": ok } })).expect("in range");
    }
    for bad in [999, 500_001] {
        let error =
            check(json!({ "conversation": { "fork_replay_max_chars": bad } })).expect_err("out of range");
        assert!(error.to_string().contains("conversation.fork_replay_max_chars"), "{error}");
    }

    for ok in [1, 20] {
        check(json!({ "attachments": { "max_per_message": ok } })).expect("in range");
    }
    check(json!({ "attachments": { "max_per_message": 0 } })).expect_err("0 is out");
    check(json!({ "attachments": { "max_per_message": 21 } })).expect_err("21 is out");

    // Total is raised to 100 MiB so that only the image bound is under test (total must be >= image).
    let image =
        |bytes: u64| json!({ "attachments": { "max_image_bytes": bytes, "max_total_bytes": 100 * MIB } });
    check(image(1024)).expect("1 KiB passes");
    check(image(1023)).expect_err("below 1 KiB");
    check(image(50 * MIB)).expect("50 MiB passes");
    check(image(50 * MIB + 1)).expect_err("above 50 MiB");

    check(json!({ "attachments": { "max_text_bytes": 2 * MIB } })).expect("2 MiB passes");
    check(json!({ "attachments": { "max_text_bytes": 2 * MIB + 1 } })).expect_err("above 2 MiB");

    check(json!({ "attachments": { "max_total_bytes": 100 * MIB } })).expect("100 MiB passes");
    check(json!({ "attachments": { "max_total_bytes": 100 * MIB + 1 } })).expect_err("above 100 MiB");
    let error = check(json!({ "attachments": { "max_image_bytes": 30 * MIB } })).expect_err("total < image");
    assert!(error.to_string().contains("attachments.max_total_bytes"), "{error}");

    let thirty_two: Vec<String> = (0..32).map(|i| format!("/root/{i}")).collect();
    check(json!({ "general": { "project_roots": thirty_two } })).expect("32 roots pass");
    let thirty_three: Vec<String> = (0..33).map(|i| format!("/root/{i}")).collect();
    check(json!({ "general": { "project_roots": thirty_three } })).expect_err("33 roots refused");
}

#[test]
fn receiver_is_unchanged_after_a_refused_patch() {
    let base = Settings::default();
    let snapshot = base.clone();
    base.apply_patch(&json!({ "shortcuts": { "steer": "Enter" } })).expect_err("refused");
    assert_eq!(base, snapshot);
}
