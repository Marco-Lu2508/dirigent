//! Acceptance tests for quick messages (CX2): create, update, delete and list with the D1 limits.
//! In-memory stores; no network, no agents.
#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use dirigent_store::{Store, StoreError};
use dirigent_types::{QuickMessageDraft, QuickMessageId, QuickMessagePatch};

fn draft(title: &str, body: &str, shortcut: Option<&str>) -> QuickMessageDraft {
    QuickMessageDraft {
        title: title.to_owned(),
        body: body.to_owned(),
        shortcut: shortcut.map(str::to_owned),
    }
}

#[test]
fn create_then_list_returns_the_message_with_equal_timestamps() {
    let store = Store::open_in_memory().expect("store");
    let created = store
        .create_quick_message(&draft("Standup", "Yesterday I\u{2026}", Some("standup")))
        .expect("create");
    let listed = store.list_quick_messages().expect("list");
    assert_eq!(listed, vec![created.clone()]);
    assert_eq!(listed[0].title, "Standup");
    assert_eq!(listed[0].body, "Yesterday I\u{2026}");
    assert_eq!(listed[0].shortcut.as_deref(), Some("standup"));
    assert_eq!(listed[0].created_at_ms, listed[0].updated_at_ms);
}

#[test]
fn duplicate_shortcut_is_a_conflict_and_writes_no_row() {
    let store = Store::open_in_memory().expect("store");
    store.create_quick_message(&draft("First", "one", Some("standup"))).expect("first");
    let err = store
        .create_quick_message(&draft("Second", "two", Some("standup")))
        .expect_err("duplicate must fail");
    match err {
        StoreError::Conflict(message) => assert!(message.contains("standup"), "{message}"),
        other => panic!("expected Conflict, got {other:?}"),
    }
    let listed = store.list_quick_messages().expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "First");
}

#[test]
fn the_201st_quick_message_reports_limit_reached() {
    let store = Store::open_in_memory().expect("store");
    for index in 0..200 {
        store
            .create_quick_message(&draft(&format!("Item {index:03}"), "body", None))
            .expect("within the cap");
    }
    let err = store.create_quick_message(&draft("One too many", "body", None)).expect_err("201st must fail");
    match err {
        StoreError::Conflict(message) => assert!(message.contains("limit reached"), "{message}"),
        other => panic!("expected Conflict, got {other:?}"),
    }
    assert_eq!(store.list_quick_messages().expect("list").len(), 200);
}

#[test]
fn update_with_shortcut_cleared_keeps_other_fields_and_advances_updated_at() {
    let store = Store::open_in_memory().expect("store");
    let created = store.create_quick_message(&draft("Standup", "body", Some("standup"))).expect("create");
    let patch = QuickMessagePatch { shortcut: Some(None), ..QuickMessagePatch::default() };
    let updated = store.update_quick_message(&created.id, &patch).expect("update");
    assert_eq!(updated.shortcut, None);
    assert_eq!(updated.title, "Standup");
    assert_eq!(updated.body, "body");
    assert_eq!(updated.created_at_ms, created.created_at_ms);
    assert!(updated.updated_at_ms > created.updated_at_ms);
    let listed = store.list_quick_messages().expect("list");
    assert_eq!(listed, vec![updated]);
}

#[test]
fn body_of_8001_characters_is_rejected_and_writes_no_row() {
    let store = Store::open_in_memory().expect("store");
    let too_long = "x".repeat(8_001);
    let err =
        store.create_quick_message(&draft("Long", &too_long, None)).expect_err("8001 characters must fail");
    assert!(matches!(err, StoreError::Rejected(_)), "{err:?}");
    assert_eq!(store.list_quick_messages().expect("list"), Vec::new());
    let at_limit = "x".repeat(8_000);
    store.create_quick_message(&draft("Limit", &at_limit, None)).expect("8000 characters are accepted");
}

#[test]
fn title_and_shortcut_limits_are_enforced() {
    let store = Store::open_in_memory().expect("store");
    let long_title = "t".repeat(81);
    assert!(matches!(
        store.create_quick_message(&draft(&long_title, "b", None)),
        Err(StoreError::Rejected(_))
    ));
    assert!(matches!(store.create_quick_message(&draft("", "b", None)), Err(StoreError::Rejected(_))));
    for bad in ["Standup", "with_underscore", "seventeen-chars-x", ""] {
        assert!(
            matches!(store.create_quick_message(&draft("T", "b", Some(bad))), Err(StoreError::Rejected(_))),
            "shortcut {bad:?} must be rejected"
        );
    }
    assert_eq!(store.list_quick_messages().expect("list"), Vec::new());
}

#[test]
fn list_orders_by_title_case_insensitively() {
    let store = Store::open_in_memory().expect("store");
    for title in ["banana", "Apple", "cherry"] {
        store.create_quick_message(&draft(title, "b", None)).expect("create");
    }
    let titles: Vec<String> =
        store.list_quick_messages().expect("list").into_iter().map(|m| m.title).collect();
    assert_eq!(titles, vec!["Apple", "banana", "cherry"]);
}

#[test]
fn update_and_delete_of_unknown_id_are_not_found() {
    let store = Store::open_in_memory().expect("store");
    let missing = QuickMessageId::new("missing");
    assert!(matches!(
        store.update_quick_message(&missing, &QuickMessagePatch::default()),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(store.delete_quick_message(&missing), Err(StoreError::NotFound(_))));
}

#[test]
fn delete_removes_the_message() {
    let store = Store::open_in_memory().expect("store");
    let created = store.create_quick_message(&draft("Gone", "b", None)).expect("create");
    store.delete_quick_message(&created.id).expect("delete");
    assert_eq!(store.list_quick_messages().expect("list"), Vec::new());
}
