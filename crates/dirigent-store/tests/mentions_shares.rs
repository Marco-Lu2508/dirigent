//! Acceptance tests for CX4: mention and share-link store on schema 0004.
//! Real SQLite files in temporary directories; no network, no agents.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use dirigent_store::{Store, StoreError};
use dirigent_types::{AgentId, SessionId, SessionInfo, SessionState, ShareId};
use rusqlite::Connection;

fn store() -> (tempfile::TempDir, std::path::PathBuf, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("dirigent.db");
    let store = Store::open(&path).expect("open");
    (dir, path, store)
}

fn add_session(store: &Store, id: &str) -> SessionId {
    let info = SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new("test-agent"),
        title: format!("Session {id}"),
        cwd: "/tmp/work".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1_000,
        updated_at_ms: 1_000,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    };
    store.insert_session(&info).expect("insert session");
    info.id
}

/// Builds a 32-byte digest from a label at run time. Stands in for SHA-256 of a token; the store only sees bytes.
fn digest(label: &str) -> [u8; 32] {
    let mut out = [0_u8; 32];
    for (i, b) in label.bytes().enumerate() {
        out[i % 32] ^= b.wrapping_add(u8::try_from(i % 256).unwrap_or(0));
    }
    out
}

// Test 1: mention from S1 to S2 is stored; a self-mention is rejected.
#[test]
fn mention_is_stored_and_self_mention_is_rejected() {
    let (_dir, _path, store) = store();
    let s1 = add_session(&store, "s1-aaaaaaaa");
    let s2 = add_session(&store, "s2-bbbbbbbb");
    store.add_mention(&s1, &s2, 7).expect("mention");
    let into = store.mentions_into(&s2).expect("list");
    assert_eq!(into.len(), 1);
    assert_eq!(into[0].from, s1);
    assert_eq!(into[0].message_seq, 7);
    assert!(matches!(store.add_mention(&s1, &s1, 1), Err(StoreError::Rejected(_))));
    assert_eq!(store.mentions_into(&s2).expect("list").len(), 1);
}

#[test]
fn mention_to_unknown_session_is_refused() {
    let (_dir, _path, store) = store();
    let s1 = add_session(&store, "s1-aaaaaaaa");
    let ghost = SessionId::new("ghost-session");
    assert!(matches!(store.add_mention(&s1, &ghost, 1), Err(StoreError::SessionNotFound(_))));
    assert!(matches!(store.add_mention(&ghost, &s1, 1), Err(StoreError::SessionNotFound(_))));
}

// Test 2: a share expiring at 1,000 ms resolves at 999 and not at 1,000.
#[test]
fn share_expires_exactly_at_expiry_time() {
    let (_dir, _path, store) = store();
    let s = add_session(&store, "s1-aaaaaaaa");
    let h = digest("token-expiry");
    store.create_share(&s, 1_000, &h).expect("create");
    assert_eq!(store.resolve(&h, 999).expect("resolve"), Some(s.clone()));
    assert_eq!(store.resolve(&h, 1_000).expect("resolve"), None);
}

// Test 3: revoked link resolves to None immediately.
#[test]
fn revoked_share_resolves_to_none() {
    let (_dir, _path, store) = store();
    let s = add_session(&store, "s1-aaaaaaaa");
    let h = digest("token-revoke");
    let created = store.create_share(&s, 9_999_999_999_999, &h).expect("create");
    assert_eq!(store.resolve(&h, 10).expect("resolve"), Some(s.clone()));
    store.revoke(&created.id, 11).expect("revoke");
    assert_eq!(store.resolve(&h, 12).expect("resolve"), None);
}

// Test 4: only the digest is stored; the plain token string appears in no TEXT column.
#[test]
fn token_plaintext_is_never_stored() {
    let (_dir, path, store) = store();
    let s = add_session(&store, "s1-aaaaaaaa");
    let token = format!("{}{}", "plain-", "token-probe-0042");
    let h = digest(&token);
    store.create_share(&s, 9_999_999_999_999, &h).expect("create");
    drop(store);
    let conn = Connection::open(&path).expect("raw open");
    let blob: Vec<u8> =
        conn.query_row("SELECT token_hash FROM share_links", [], |r| r.get(0)).expect("hash row");
    assert_eq!(blob.as_slice(), h.as_slice());
    let mut stmt = conn
        .prepare("SELECT name FROM pragma_table_info('share_links') WHERE type = 'TEXT'")
        .expect("columns");
    let text_cols: Vec<String> =
        stmt.query_map([], |r| r.get(0)).expect("q").collect::<Result<_, _>>().expect("rows");
    for col in text_cols {
        let found: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM share_links WHERE instr(\"{col}\", ?1) > 0"),
                [token.as_str()],
                |r| r.get(0),
            )
            .expect("scan");
        assert_eq!(found, 0, "plain token found in column {col}");
    }
}

// Test 5: list_shares output carries no hash; the JSON has no token_hash key.
#[test]
fn list_shares_never_exposes_the_hash() {
    let (_dir, _path, store) = store();
    let s = add_session(&store, "s1-aaaaaaaa");
    let h = digest("token-list");
    store.create_share(&s, 9_999_999_999_999, &h).expect("create");
    let listed = store.list_shares(&s).expect("list");
    assert_eq!(listed.len(), 1);
    let json = serde_json::to_string(&listed).expect("json");
    assert!(!json.contains("token_hash"));
    assert!(!json.contains(&format!("{:?}", h.as_slice())));
    assert!(!json.contains("\"hash\""));
}

#[test]
fn views_and_revoke_track_state_and_unknown_ids_fail() {
    let (_dir, _path, store) = store();
    let s = add_session(&store, "s1-aaaaaaaa");
    let created = store.create_share(&s, 9_999_999_999_999, &digest("token-views")).expect("create");
    store.bump_views(&created.id).expect("bump");
    store.bump_views(&created.id).expect("bump");
    store.revoke(&created.id, 50).expect("revoke");
    store.revoke(&created.id, 90).expect("second revoke keeps first time");
    let listed = store.list_shares(&s).expect("list");
    assert_eq!(listed[0].views, 2);
    assert_eq!(listed[0].revoked_at_ms, Some(50));
    let missing = ShareId::new("no-such-share");
    assert!(matches!(store.revoke(&missing, 1), Err(StoreError::NotFound(_))));
    assert!(matches!(store.bump_views(&missing), Err(StoreError::NotFound(_))));
}
