//! Acceptance tests for the store, from docs/plans/P0.md (T3). Test 7 is ignored in debug builds; run it with
//! `cargo test -p dirigent-store --release -- --ignored`.

use std::path::Path;
use std::time::Instant;

use dirigent_store::{Store, StoreError};
use dirigent_types::{
    AgentId, MessageId, PermissionOption, PermissionOptionKind, PermissionRequest, PermissionRequestId,
    PermissionResolution, PlanEntry, PlanEntryPriority, PlanEntryStatus, SessionEventKind, SessionId,
    SessionInfo, SessionState, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent,
    ToolKind, Transcript, TranscriptItem,
};

fn session(id: &str, state: SessionState, updated_at_ms: i64) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new("test-agent"),
        title: format!("Session {id}"),
        cwd: "/tmp/work".to_owned(),
        state,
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

/// Every event kind a transcript can contain, in the order an agent would produce them.
fn sample_events() -> Vec<SessionEventKind> {
    let plan = vec![PlanEntry {
        content: "Read the code".into(),
        priority: PlanEntryPriority::High,
        status: PlanEntryStatus::Pending,
    }];
    vec![
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new("u1"),
            text: "Fix it".into(),
            attachments: Vec::new(),
        }),
        SessionEventKind::StateChanged(SessionState::Running),
        SessionEventKind::ThoughtChunk { id: MessageId::new("t1"), text: "Let me ".into() },
        SessionEventKind::ThoughtChunk { id: MessageId::new("t1"), text: "look.".into() },
        SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("c1"),
            title: "Read file".into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Pending,
            content: vec![],
            locations: vec![],
            raw_input: None,
        })),
        SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            status: Some(ToolCallStatus::InProgress),
            ..ToolCallUpdate::new("c1")
        }),
        SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            status: Some(ToolCallStatus::Completed),
            content: Some(vec![ToolContent::Text { text: "fn main() {}".into() }]),
            ..ToolCallUpdate::new("c1")
        }),
        SessionEventKind::PlanUpdated { entries: plan },
        SessionEventKind::AgentMessageChunk { id: MessageId::new("m1"), text: "Done ".into() },
        SessionEventKind::AgentMessageChunk { id: MessageId::new("m1"), text: "reading.".into() },
        SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
            id: PermissionRequestId::new("p1"),
            tool_call_id: Some(ToolCallId::new("c1")),
            title: "Allow edit?".into(),
            options: vec![PermissionOption {
                id: "allow".into(),
                name: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
            resolution: None,
        })),
        SessionEventKind::PermissionResolved {
            id: PermissionRequestId::new("p1"),
            resolution: PermissionResolution::Selected { option_id: "allow".into() },
        },
        SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn },
    ]
}

#[test]
fn crud_insert_get_list_rename_state_and_delete() -> Result<(), StoreError> {
    let store = Store::open_in_memory()?;
    let a = session("a", SessionState::Idle, 100);
    let b = session("b", SessionState::Starting, 300);
    let c = session("c", SessionState::Idle, 200);
    store.insert_session(&a)?;
    store.insert_session(&b)?;
    store.insert_session(&c)?;

    assert_eq!(store.get_session(&SessionId::new("a"))?, Some(a.clone()));
    assert_eq!(store.get_session(&SessionId::new("missing"))?, None);

    let ids: Vec<String> = store.list_sessions()?.into_iter().map(|s| s.id.to_string()).collect();
    assert_eq!(ids, ["b", "c", "a"], "list must be updated_at_ms descending");

    store.rename_session(&SessionId::new("a"), "Renamed", 400)?;
    let renamed = store.get_session(&SessionId::new("a"))?.ok_or(StoreError::SessionNotFound("a".into()))?;
    assert_eq!(renamed.title, "Renamed");
    assert_eq!(renamed.updated_at_ms, 400);

    store.update_session_state(&SessionId::new("b"), &SessionState::Failed { reason: "boom".into() }, 500)?;
    let updated = store.get_session(&SessionId::new("b"))?.ok_or(StoreError::SessionNotFound("b".into()))?;
    assert_eq!(updated.state, SessionState::Failed { reason: "boom".into() });
    assert_eq!(updated.updated_at_ms, 500);

    let id = SessionId::new("c");
    store.append_events(&id, &[SessionEventKind::TitleChanged("x".into())])?;
    store.delete_session(&id)?;
    assert_eq!(store.get_session(&id)?, None);
    assert!(store.load_events(&id)?.is_empty(), "events must be removed with their session");

    assert!(matches!(
        store.rename_session(&SessionId::new("nope"), "x", 1),
        Err(StoreError::SessionNotFound(_))
    ));
    Ok(())
}

#[test]
fn migrations_are_idempotent_and_versioned() -> Result<(), StoreError> {
    let dir = tempfile::tempdir().map_err(|e| StoreError::SessionNotFound(e.to_string()))?;
    let path = dir.path().join("dirigent.db");
    drop(Store::open(&path)?);
    drop(Store::open(&path)?);

    let conn = rusqlite::Connection::open(&path)?;
    let versions: i64 = conn.query_row("SELECT COUNT(*) FROM schema_version", [], |row| row.get(0))?;
    let files = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .map_err(|e| StoreError::SessionNotFound(e.to_string()))?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "sql"))
        .count();
    assert_eq!(versions, i64::try_from(files).unwrap_or(-1));
    Ok(())
}

#[test]
fn transcript_from_log_matches_direct_fold() -> Result<(), StoreError> {
    let store = Store::open_in_memory()?;
    let id = SessionId::new("s1");
    store.insert_session(&session("s1", SessionState::Running, 1))?;
    let events = sample_events();
    store.append_events(&id, &events)?;

    let mut expected = Transcript::new();
    for event in &events {
        expected.apply(event);
    }
    assert_eq!(store.load_transcript(&id)?, expected);
    assert_eq!(store.load_events(&id)?, events);
    Ok(())
}

#[test]
fn recover_after_restart_changes_only_busy_sessions() -> Result<(), StoreError> {
    let store = Store::open_in_memory()?;
    let states = [
        ("starting", SessionState::Starting),
        ("running", SessionState::Running),
        ("awaiting", SessionState::AwaitingPermission),
        ("input", SessionState::AwaitingInput),
        ("idle", SessionState::Idle),
        ("closed", SessionState::Closed),
        ("failed", SessionState::Failed { reason: "earlier".into() }),
    ];
    for (id, state) in &states {
        store.insert_session(&session(id, state.clone(), 10))?;
    }

    assert_eq!(store.recover_after_restart(999, &[])?, 4);

    for (id, original) in &states {
        let now =
            store.get_session(&SessionId::new(*id))?.ok_or(StoreError::SessionNotFound((*id).into()))?;
        if original.is_busy() || matches!(original, SessionState::Starting) {
            assert_eq!(now.state, SessionState::Failed { reason: "server restarted".into() }, "{id}");
            assert_eq!(now.updated_at_ms, 999, "{id}");
        } else {
            assert_eq!(&now.state, original, "{id} must be unchanged");
            assert_eq!(now.updated_at_ms, 10, "{id} must keep its timestamp");
        }
    }
    assert_eq!(store.recover_after_restart(1_000, &[])?, 0, "second run finds nothing busy");
    Ok(())
}

#[test]
fn auth_sessions_expire_and_purge() -> Result<(), StoreError> {
    let store = Store::open_in_memory()?;
    store.create_auth_session("hash-a", "csrf-a", 1_000, 500)?;
    store.create_auth_session("hash-b", "csrf-b", 1_000, 5_000)?;

    let live =
        store.get_auth_session("hash-a", 1_400)?.ok_or(StoreError::SessionNotFound("hash-a".into()))?;
    assert_eq!(live.csrf_token, "csrf-a");
    assert_eq!(live.expires_at_ms, 1_500);
    assert_eq!(store.get_auth_session("hash-a", 1_500)?, None, "expired at expires_at_ms");

    store.touch_auth_session("hash-b", 2_000)?;
    let touched =
        store.get_auth_session("hash-b", 2_000)?.ok_or(StoreError::SessionNotFound("hash-b".into()))?;
    assert_eq!(touched.last_seen_ms, 2_000);

    assert_eq!(store.purge_expired_auth_sessions(2_000)?, 1);
    assert_eq!(store.purge_expired_auth_sessions(2_000)?, 0);
    assert!(store.get_auth_session("hash-b", 2_000)?.is_some());

    store.delete_auth_session("hash-b")?;
    assert_eq!(store.get_auth_session("hash-b", 2_000)?, None);
    Ok(())
}

#[test]
fn data_survives_reopening_the_file() -> Result<(), StoreError> {
    let dir = tempfile::tempdir().map_err(|e| StoreError::SessionNotFound(e.to_string()))?;
    let path = dir.path().join("dirigent.db");
    let id = SessionId::new("persisted");
    let events = sample_events();
    {
        let store = Store::open(&path)?;
        store.insert_session(&session("persisted", SessionState::Idle, 42))?;
        store.append_events(&id, &events)?;
        store.set_setting("theme", &serde_json::json!({"accent": "teal"}))?;
        store.create_auth_session("hash", "csrf", 0, 10_000)?;
    }
    let store = Store::open(&path)?;
    assert_eq!(store.get_session(&id)?.map(|s| s.updated_at_ms), Some(42));
    assert_eq!(store.load_events(&id)?, events);
    assert_eq!(store.get_setting("theme")?, Some(serde_json::json!({"accent": "teal"})));
    assert!(store.get_auth_session("hash", 1)?.is_some());
    Ok(())
}

#[test]
#[ignore = "performance check: run with `cargo test -p dirigent-store --release -- --ignored --nocapture`"]
fn bulk_chunks_append_and_load_within_budget() -> Result<(), StoreError> {
    const TOTAL: usize = 100_000;
    const BATCH: usize = 500;
    let dir = tempfile::tempdir().map_err(|e| StoreError::SessionNotFound(e.to_string()))?;
    let store = Store::open(&dir.path().join("bulk.db"))?;
    let id = SessionId::new("bulk");
    store.insert_session(&session("bulk", SessionState::Running, 1))?;
    let message = MessageId::new("m-bulk");
    let chunks: Vec<SessionEventKind> = (0..TOTAL)
        .map(|n| SessionEventKind::AgentMessageChunk { id: message.clone(), text: format!("chunk {n} ") })
        .collect();

    let started = Instant::now();
    for batch in chunks.chunks(BATCH) {
        store.append_events(&id, batch)?;
    }
    let append = started.elapsed();

    let started = Instant::now();
    let transcript = store.load_transcript(&id)?;
    let load = started.elapsed();

    println!("append {TOTAL} chunks in batches of {BATCH}: {append:?}");
    println!("load_transcript of {TOTAL} chunks: {load:?}");
    assert!(append.as_secs_f64() < 2.0, "append took {append:?}");
    assert!(load.as_secs_f64() < 2.0, "load took {load:?}");
    assert_eq!(transcript.items.len(), 1);
    Ok(())
}
