//! CX0 acceptance tests (P2 plan `P2-chat-tasks-1.md`): round trips, golden wire forms, tag and share validation.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Serialises `value`, decodes it again and compares the two values.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let json = serde_json::to_string(value).unwrap();
    let back: T = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{json}: {e}"));
    assert_eq!(&back, value, "{json}");
}

/// Decodes `text` into `T`, re-serialises it pretty-printed with a final newline and compares the bytes.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

fn tag(text: &str) -> Tag {
    Tag::new(text).unwrap()
}

/// Test 1: every type of section 5 round-trips through `serde_json`.
#[test]
fn every_chat_type_round_trips() {
    round_trip(&QuickMessage {
        id: QuickMessageId::new("qm1"),
        title: "Greeting".into(),
        body: "Hello".into(),
        shortcut: Some("/hi".into()),
        created_at_ms: 1,
        updated_at_ms: 2,
    });
    round_trip(&QuickMessageDraft { title: "t".into(), body: "b".into(), shortcut: None });
    round_trip(&QuickMessagePatch { title: Some("new".into()), body: None, shortcut: None });
    round_trip(&QuickMessagePatch { title: None, body: None, shortcut: Some(None) });
    round_trip(&QuickMessagePatch { title: None, body: None, shortcut: Some(Some("/x".into())) });
    round_trip(&QuickMessagePatch::default());
    round_trip(&tag("good_1"));
    round_trip(&SessionTags { session: SessionId::new("s1"), tags: vec![tag("good"), tag("ui-1")] });
    round_trip(&TagCounts { counts: vec![(tag("good"), 2)] });
    round_trip(&Mention {
        from: SessionId::new("s1"),
        to: SessionId::new("s2"),
        message_seq: 7,
        created_at_ms: 1_700_000_000_000,
    });
    round_trip(&ShareDraft { expires_in_days: 7 });
    round_trip(&ShareCreated {
        id: ShareId::new("sh1"),
        url: "https://dirigent.example/share/synthetic-path".into(),
        token_once: "synthetic-token-0001".into(),
        expires_at_ms: 1_700_000_000_000,
    });
    round_trip(&ShareSummary {
        id: ShareId::new("sh1"),
        created_at_ms: 1,
        expires_at_ms: 2,
        revoked_at_ms: Some(3),
        views: 4,
    });
    round_trip(&ImportError::NotEnvelope);
    round_trip(&ImportError::UnsupportedVersion(2));
    round_trip(&ImportError::LossyFormat(ExportFormat::Markdown));
    round_trip(&ImportError::Malformed { line: 3 });
    round_trip(&ImportError::TooLarge);
    for format in [ExportFormat::Html, ExportFormat::Jsonl, ExportFormat::Markdown] {
        round_trip(&format);
    }
}

#[test]
fn quick_message_matches_golden() {
    check::<QuickMessage>("quick_message.json", include_str!("golden_chat/quick_message.json"));
}

#[test]
fn quick_message_patch_shortcut_null_matches_golden() {
    check::<QuickMessagePatch>(
        "quick_message_patch_shortcut_null.json",
        include_str!("golden_chat/quick_message_patch_shortcut_null.json"),
    );
}

#[test]
fn session_tags_matches_golden() {
    check::<SessionTags>("session_tags.json", include_str!("golden_chat/session_tags.json"));
}

#[test]
fn tag_counts_matches_golden() {
    check::<TagCounts>("tag_counts.json", include_str!("golden_chat/tag_counts.json"));
}

#[test]
fn mention_matches_golden() {
    check::<Mention>("mention.json", include_str!("golden_chat/mention.json"));
}

#[test]
fn share_created_matches_golden() {
    check::<ShareCreated>("share_created.json", include_str!("golden_chat/share_created.json"));
}

#[test]
fn import_error_variants_match_golden() {
    check::<ImportError>(
        "import_error_not_envelope.json",
        include_str!("golden_chat/import_error_not_envelope.json"),
    );
    check::<ImportError>(
        "import_error_unsupported_version.json",
        include_str!("golden_chat/import_error_unsupported_version.json"),
    );
    check::<ImportError>(
        "import_error_lossy_format.json",
        include_str!("golden_chat/import_error_lossy_format.json"),
    );
    check::<ImportError>(
        "import_error_malformed.json",
        include_str!("golden_chat/import_error_malformed.json"),
    );
    check::<ImportError>(
        "import_error_too_large.json",
        include_str!("golden_chat/import_error_too_large.json"),
    );
}

#[test]
fn export_format_variants_match_golden() {
    check::<ExportFormat>("export_format_html.json", include_str!("golden_chat/export_format_html.json"));
    check::<ExportFormat>("export_format_jsonl.json", include_str!("golden_chat/export_format_jsonl.json"));
    check::<ExportFormat>(
        "export_format_markdown.json",
        include_str!("golden_chat/export_format_markdown.json"),
    );
}

/// Test 2 (coverage): every file in `tests/golden_chat/` is named by one of the tests above.
#[test]
fn every_golden_file_is_covered() {
    const COVERED: &[&str] = &[
        "quick_message.json",
        "quick_message_patch_shortcut_null.json",
        "session_tags.json",
        "tag_counts.json",
        "mention.json",
        "share_created.json",
        "import_error_not_envelope.json",
        "import_error_unsupported_version.json",
        "import_error_lossy_format.json",
        "import_error_malformed.json",
        "import_error_too_large.json",
        "export_format_html.json",
        "export_format_jsonl.json",
        "export_format_markdown.json",
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_chat");
    let mut found: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    let mut covered: Vec<String> = COVERED.iter().map(|name| (*name).to_owned()).collect();
    covered.sort();
    assert_eq!(found, covered);
}

/// Test 3: tag validation (D2).
#[test]
fn tag_validation_follows_d2() {
    assert_eq!(Tag::new("Good-1"), Err(TagError::Character));
    assert!(Tag::new("good_1").is_ok());
    assert_eq!(Tag::new(""), Err(TagError::Length));
    assert_eq!(Tag::new("a".repeat(33)), Err(TagError::Length));
    assert!(Tag::new("a".repeat(32)).is_ok());
    // Decoding goes through the same check.
    assert!(serde_json::from_str::<Tag>("\"Good-1\"").is_err());
    assert_eq!(serde_json::from_str::<Tag>("\"good_1\"").unwrap(), tag("good_1"));
}

/// Test 4: share lifetime is 1 to 30 days, default 7.
#[test]
fn share_draft_lifetime_is_checked() {
    assert_eq!(ShareDraft { expires_in_days: 0 }.validate(), Err(ShareDraftError::ExpiryOutOfRange));
    assert_eq!(ShareDraft { expires_in_days: 31 }.validate(), Err(ShareDraftError::ExpiryOutOfRange));
    assert!(ShareDraft { expires_in_days: 1 }.validate().is_ok());
    assert!(ShareDraft { expires_in_days: 30 }.validate().is_ok());
    let default: ShareDraft = serde_json::from_str("{}").unwrap();
    assert_eq!(default.expires_in_days, 7);
}
