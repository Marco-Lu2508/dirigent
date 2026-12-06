//! Acceptance tests for CX3: the session tag store on schema 0004.
//! Real SQLite files in temporary directories; no network, no agents.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use dirigent_store::Store;
use dirigent_types::{AgentId, SessionId, SessionInfo, SessionState, Tag};

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("dirigent.db")).expect("open");
    (dir, store)
}

fn session(id: &str, updated_at_ms: i64) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new("test-agent"),
        title: format!("Session {id}"),
        cwd: "/tmp/work".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1_000,
        updated_at_ms,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    }
}

fn tags(names: &[&str]) -> Vec<Tag> {
    names.iter().map(|n| Tag::new(*n).expect("valid tag")).collect()
}

fn names(list: &[Tag]) -> Vec<&str> {
    list.iter().map(Tag::as_str).collect()
}

/// Test 1: setting `["alpha", "beta"]` then `["beta"]` leaves only `beta`.
#[test]
fn set_replaces_the_whole_set() {
    let (_dir, store) = store();
    let s = SessionId::new("s-1");
    store.insert_session(&session("s-1", 10)).expect("insert");

    store.set_tags(&s, &tags(&["alpha", "beta"])).expect("first set");
    store.set_tags(&s, &tags(&["beta"])).expect("second set");

    assert_eq!(names(&store.tags_of(&s).expect("tags")), vec!["beta"]);
}

/// Test 2: 17 tags are refused and the previous set is kept (transaction rolled back).
#[test]
fn seventeen_tags_fail_and_keep_previous_set() {
    let (_dir, store) = store();
    let s = SessionId::new("s-1");
    store.insert_session(&session("s-1", 10)).expect("insert");
    store.set_tags(&s, &tags(&["alpha", "beta"])).expect("first set");

    let seventeen: Vec<String> = (0..17).map(|i| format!("t{i}")).collect();
    let refs: Vec<&str> = seventeen.iter().map(String::as_str).collect();
    let result = store.set_tags(&s, &tags(&refs));

    assert!(result.is_err(), "17 tags must be refused");
    assert_eq!(names(&store.tags_of(&s).expect("tags")), vec!["alpha", "beta"]);
}

/// Test 2 (boundary): exactly 16 distinct tags are accepted.
#[test]
fn sixteen_tags_are_accepted() {
    let (_dir, store) = store();
    let s = SessionId::new("s-1");
    store.insert_session(&session("s-1", 10)).expect("insert");
    let sixteen: Vec<String> = (0..16).map(|i| format!("t{i}")).collect();
    let refs: Vec<&str> = sixteen.iter().map(String::as_str).collect();

    store.set_tags(&s, &tags(&refs)).expect("16 tags");

    assert_eq!(store.tags_of(&s).expect("tags").len(), 16);
}

/// Test 3: three sessions, two tagged `alpha`, one of them archived.
#[test]
fn sessions_with_tag_filters_by_archive_state() {
    let (_dir, store) = store();
    for (id, ts) in [("a", 30), ("b", 20), ("c", 10)] {
        store.insert_session(&session(id, ts)).expect("insert");
    }
    let alpha = Tag::new("alpha").expect("tag");
    store.set_tags(&SessionId::new("a"), std::slice::from_ref(&alpha)).expect("tag a");
    store.set_tags(&SessionId::new("b"), std::slice::from_ref(&alpha)).expect("tag b");
    store.set_tags(&SessionId::new("c"), std::slice::from_ref(&alpha)).expect("tag c");
    store.set_archived(&SessionId::new("c"), Some(99)).expect("archive c");

    let active = store.sessions_with_tag(&alpha, false, 50).expect("active");
    assert_eq!(active, vec![SessionId::new("a"), SessionId::new("b")]);

    let archived = store.sessions_with_tag(&alpha, true, 50).expect("archived");
    assert_eq!(archived, vec![SessionId::new("c")]);
}

/// Limit above 200 is refused; counts reflect the stored sets.
#[test]
fn limit_is_capped_and_counts_are_exact() {
    let (_dir, store) = store();
    store.insert_session(&session("a", 1)).expect("insert");
    store.insert_session(&session("b", 2)).expect("insert");
    store.set_tags(&SessionId::new("a"), &tags(&["alpha", "beta"])).expect("a");
    store.set_tags(&SessionId::new("b"), &tags(&["alpha"])).expect("b");

    let alpha = Tag::new("alpha").expect("tag");
    assert!(store.sessions_with_tag(&alpha, false, 201).is_err());

    let counts = store.counts().expect("counts");
    let pairs: Vec<(&str, u32)> = counts.counts.iter().map(|(t, n)| (t.as_str(), *n)).collect();
    assert_eq!(pairs, vec![("alpha", 2), ("beta", 1)]);
}

/// Correctness on 1,000 rows (the 100,000-row p95 check is a bench target, not a unit test).
#[test]
fn lookup_is_correct_on_one_thousand_sessions() {
    let (_dir, store) = store();
    let alpha = Tag::new("alpha").expect("tag");
    for i in 0..1_000_i64 {
        let id = format!("s-{i}");
        store.insert_session(&session(&id, i)).expect("insert");
        if i % 2 == 0 {
            store.set_tags(&SessionId::new(&id), std::slice::from_ref(&alpha)).expect("tag");
        }
    }
    let found = store.sessions_with_tag(&alpha, false, 200).expect("lookup");
    assert_eq!(found.len(), 200);
    assert_eq!(found[0], SessionId::new("s-998"));
}
