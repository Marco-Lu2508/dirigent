//! Acceptance tests for CV-09: sessions, prompt queue and attachments on schema 0002.
//! Real SQLite files in temporary directories; no network, no agents.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use dirigent_store::{AttachmentRecord, DetailPatch, QUEUE_CAP, Store, StoreError};
use dirigent_types::{
    ActivityOutcome, AgentBinding, AgentCapabilities, AgentId, AttachmentId, AttachmentKind, AttachmentMeta,
    ContextUsage, ForkKind, ForkOrigin, MessageId, ProjectId, QueueItemId, QueuedMessage, SessionEventKind,
    SessionId, SessionInfo, SessionState, TitleSource,
};
use rusqlite::Connection;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Store::open(&dir.path().join("dirigent.db")).expect("open store");
    (dir, store)
}

/// A raw connection to the same file, with the store's pragmas, for planting rows the API cannot write.
fn raw(dir: &tempfile::TempDir) -> Connection {
    let conn = Connection::open(dir.path().join("dirigent.db")).expect("raw connection");
    conn.pragma_update(None, "foreign_keys", true).expect("foreign keys");
    conn
}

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

fn queued(id: &str, text: &str) -> QueuedMessage {
    QueuedMessage {
        id: QueueItemId::new(id),
        text: text.to_owned(),
        attachments: Vec::new(),
        created_at_ms: 5,
    }
}

fn attachment(id: &str, sha: &str, created_at_ms: i64) -> AttachmentRecord {
    AttachmentRecord {
        meta: AttachmentMeta {
            id: AttachmentId::new(id),
            name: format!("{id}.txt"),
            mime: "text/plain".to_owned(),
            kind: AttachmentKind::Text,
            size: 12,
        },
        sha256: sha.to_owned(),
        created_at_ms,
    }
}

// 1. New columns round-trip through insert, get and list; the binding and profile accessors work.
#[test]
fn new_columns_round_trip() {
    let (dir, store) = store();
    raw(&dir)
        .execute("INSERT INTO projects (id, name, path, created_at_ms, updated_at_ms) VALUES ('p1', 'P', '/p', 1, 1)", [])
        .expect("project row");
    let mut info = session("s1", SessionState::Idle, 10);
    info.project_id = Some(ProjectId::new("p1"));
    info.archived_at_ms = Some(20);
    info.forked_from = Some(ForkOrigin {
        session_id: SessionId::new("s0"),
        title: "Source".to_owned(),
        anchor: MessageId::new("m1"),
        kind: ForkKind::AfterReply,
    });
    info.activity = Some(dirigent_types::ActivityMark {
        at_ms: 30,
        outcome: ActivityOutcome::Cancelled,
        unhandled: true,
    });
    info.agent_session_id = Some("agent-42".to_owned());
    info.profile = Some("work".to_owned());
    store.insert_session(&info).expect("insert");

    assert_eq!(store.get_session(&info.id).expect("get"), Some(info.clone()));
    assert_eq!(store.list_sessions_by(true).expect("archived list"), vec![info.clone()]);

    let binding = AgentBinding { handle: Some("h".to_owned()), ..AgentBinding::new("agent-42") };
    store.set_agent_binding(&info.id, Some(&binding)).expect("binding");
    assert_eq!(store.agent_binding(&info.id).expect("read binding"), Some(binding));
    assert_eq!(store.get_agent_session_id(&info.id).expect("indexed id"), Some("agent-42".to_owned()));
    store.set_agent_binding(&info.id, None).expect("clear binding");
    assert_eq!(store.agent_binding(&info.id).expect("read cleared"), None);
    assert_eq!(store.profile(&info.id).expect("profile"), Some("work".to_owned()));
}

// 2. Archived sessions are excluded from list_sessions; set_archived keeps updated_at_ms.
#[test]
fn archive_filters_lists_and_keeps_updated_time() {
    let (_dir, store) = store();
    store.insert_session(&session("active", SessionState::Idle, 100)).expect("insert");
    store.insert_session(&session("old", SessionState::Idle, 50)).expect("insert");
    store.set_archived(&SessionId::new("old"), Some(900)).expect("archive");

    let active: Vec<String> =
        store.list_sessions().expect("list").into_iter().map(|s| s.id.to_string()).collect();
    assert_eq!(active, vec!["active".to_owned()]);
    let archived = store.list_sessions_by(true).expect("archived");
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].id, SessionId::new("old"));
    assert_eq!(archived[0].archived_at_ms, Some(900));
    assert_eq!(archived[0].updated_at_ms, 50, "archiving must not touch updated_at_ms");
}

// 3. set_title follows TitleSource::accepts for all 16 pairs; rename_session yields `user`.
#[test]
fn title_ranking_covers_all_sixteen_pairs() {
    use TitleSource::{Agent, Auto, Default as Def, User};
    // (current, proposed, expected accepted): a user title is final; otherwise the source must not rank lower.
    let table = [
        (Def, Def, true),
        (Def, Auto, true),
        (Def, Agent, true),
        (Def, User, true),
        (Auto, Def, false),
        (Auto, Auto, true),
        (Auto, Agent, true),
        (Auto, User, true),
        (Agent, Def, false),
        (Agent, Auto, false),
        (Agent, Agent, true),
        (Agent, User, true),
        (User, Def, false),
        (User, Auto, false),
        (User, Agent, false),
        (User, User, true),
    ];
    for (current, proposed, expected) in table {
        let (_dir, store) = store();
        let id = SessionId::new("s");
        store.insert_session(&session("s", SessionState::Idle, 1)).expect("insert");
        if current != Def {
            assert!(store.set_title(&id, "first", current, 2).expect("seed"), "seed {current:?}");
        }
        let stored = store.set_title(&id, "second", proposed, 3).expect("set_title");
        assert_eq!(stored, expected, "{current:?} -> {proposed:?}");
        let expected_source = if expected { proposed } else { current };
        assert_eq!(
            store.get_title_source(&id).expect("source"),
            expected_source,
            "{current:?} -> {proposed:?}"
        );
    }
}

#[test]
fn rename_marks_title_as_user_and_blocks_automatic_titles() {
    let (_dir, store) = store();
    let id = SessionId::new("s");
    store.insert_session(&session("s", SessionState::Idle, 1)).expect("insert");
    store.rename_session(&id, "Mine", 2).expect("rename");
    assert_eq!(store.get_title_source(&id).expect("source"), TitleSource::User);
    assert!(!store.set_title(&id, "Auto", TitleSource::Auto, 3).expect("refused"));
    assert_eq!(store.get_session(&id).expect("get").expect("row").title, "Mine");
}

// 4. put_detail patches one field and keeps the others; a corrupt JSON column is a Json error, not a panic.
#[test]
fn detail_patch_keeps_other_fields_and_corrupt_json_is_an_error() {
    let (dir, store) = store();
    let id = SessionId::new("s");
    store.insert_session(&session("s", SessionState::Idle, 1)).expect("insert");
    let usage = ContextUsage { used: 7, size: 100, cost: None, last_turn: None };
    store
        .put_detail(&id, &DetailPatch { usage: Some(usage.clone()), ..DetailPatch::default() })
        .expect("usage");
    let caps = AgentCapabilities { resume_session: true, ..AgentCapabilities::default() };
    store.put_detail(&id, &DetailPatch { capabilities: Some(caps), ..DetailPatch::default() }).expect("caps");
    let detail = store.get_detail(&id).expect("detail");
    assert_eq!(detail.usage, Some(usage), "usage survives the capabilities patch");
    assert_eq!(detail.capabilities, caps);
    assert_eq!(detail.queue.items.len(), 0);

    raw(&dir).execute("UPDATE sessions SET detail = '{not json' WHERE id = 's'", []).expect("corrupt");
    assert!(matches!(store.get_detail(&id), Err(StoreError::Json(_))));
    assert!(matches!(store.put_detail(&id, &DetailPatch::default()), Err(StoreError::Json(_))));
}

// 5. Activity: mark sets unhandled; clear one; clear-all skips busy sessions; clearing twice changes nothing.
#[test]
fn activity_marks_clear_and_skip_busy_sessions() {
    let (_dir, store) = store();
    let (a, b, busy) = (SessionId::new("a"), SessionId::new("b"), SessionId::new("busy"));
    store.insert_session(&session("a", SessionState::Idle, 1)).expect("a");
    store.insert_session(&session("b", SessionState::Idle, 1)).expect("b");
    store.insert_session(&session("busy", SessionState::Running, 1)).expect("busy");

    store.mark_activity(&a, ActivityOutcome::Finished, 10).expect("mark a");
    store.mark_activity(&b, ActivityOutcome::Failed, 11).expect("mark b");
    store.mark_activity(&busy, ActivityOutcome::Cancelled, 12).expect("mark busy");
    let mark = store.get_session(&a).expect("get").expect("row").activity.expect("mark");
    assert!(mark.unhandled);
    assert_eq!(mark.at_ms, 10);

    assert_eq!(store.clear_activity(std::slice::from_ref(&a)).expect("clear a"), vec![a.clone()]);
    assert_eq!(
        store.clear_activity(std::slice::from_ref(&a)).expect("clear a again"),
        Vec::<SessionId>::new()
    );
    assert!(!store.get_session(&a).expect("get").expect("row").activity.expect("mark").unhandled);

    let cleared = store.clear_activity(&[]).expect("clear all");
    assert_eq!(cleared, vec![b.clone()], "busy session keeps its mark");
    assert!(store.get_session(&busy).expect("get").expect("row").activity.expect("mark").unhandled);
    assert_eq!(store.clear_activity(&[]).expect("again").len(), 0);
}

// 7. recover_after_restart leaves busy sessions of reattachable agents untouched; other busy sessions still fail.
#[test]
fn restart_recovery_skips_reattachable_agents() {
    let (_dir, store) = store();
    let prime = session("prime-run", SessionState::Running, 1);
    let mut prime = prime;
    prime.agent_id = AgentId::new("prime");
    store.insert_session(&prime).expect("prime");
    let mut acp = session("acp-run", SessionState::Running, 1);
    acp.agent_id = AgentId::new("claude");
    store.insert_session(&acp).expect("acp");

    assert_eq!(store.recover_after_restart(500, &[AgentId::new("prime")]).expect("recover"), 1);

    let kept = store.get_session(&SessionId::new("prime-run")).expect("get").expect("row");
    assert_eq!(kept.state, SessionState::Running, "reattachable session keeps its state");
    assert_eq!(kept.updated_at_ms, 1, "reattachable session keeps its timestamp");
    let failed = store.get_session(&SessionId::new("acp-run")).expect("get").expect("row");
    assert_eq!(failed.state, SessionState::Failed { reason: "server restarted".to_owned() });
}

// 6. recover_after_restart fails busy sessions, pauses queues, marks them; idle sessions are untouched.
#[test]
fn restart_recovery_fails_busy_and_pauses_queues() {
    let (_dir, store) = store();
    store.insert_session(&session("run", SessionState::Running, 1)).expect("run");
    store.insert_session(&session("wait", SessionState::AwaitingInput, 1)).expect("wait");
    store.insert_session(&session("idle", SessionState::Idle, 1)).expect("idle");
    store.insert_session(&session("closed", SessionState::Closed, 1)).expect("closed");
    store.queue_push(&SessionId::new("run"), &queued("q1", "next")).expect("queue");

    assert_eq!(store.recover_after_restart(500, &[]).expect("recover"), 2);

    let run = store.get_session(&SessionId::new("run")).expect("get").expect("row");
    assert_eq!(run.state, SessionState::Failed { reason: "server restarted".to_owned() });
    assert_eq!(run.updated_at_ms, 500);
    let mark = run.activity.expect("unhandled failure mark");
    assert_eq!((mark.outcome, mark.unhandled, mark.at_ms), (ActivityOutcome::Failed, true, 500));
    assert!(store.queue_load(&SessionId::new("run")).expect("queue").paused);
    assert!(store.get_session(&SessionId::new("wait")).expect("get").expect("row").activity.is_some());

    let idle = store.get_session(&SessionId::new("idle")).expect("get").expect("row");
    assert_eq!(idle.state, SessionState::Idle);
    assert_eq!(idle.updated_at_ms, 1);
    assert!(idle.activity.is_none());
    assert!(!store.queue_load(&SessionId::new("idle")).expect("queue").paused);
}

#[test]
fn detach_closes_only_idle_sessions() {
    let (_dir, store) = store();
    store.insert_session(&session("idle", SessionState::Idle, 1)).expect("idle");
    store.insert_session(&session("run", SessionState::Running, 1)).expect("run");
    assert_eq!(store.detach_idle_sessions(700, &[]).expect("detach"), 1);
    let idle = store.get_session(&SessionId::new("idle")).expect("get").expect("row");
    assert_eq!(idle.state, SessionState::Closed);
    assert_eq!(idle.updated_at_ms, 700);
    assert_eq!(
        store.get_session(&SessionId::new("run")).expect("get").expect("row").state,
        SessionState::Running
    );
}

// 7. create_fork is atomic: a duplicate id leaves no rows or events; success keeps event order, context and links.
#[test]
fn fork_is_atomic_and_keeps_order_context_and_links() {
    let (_dir, store) = store();
    let source = SessionId::new("src");
    store.insert_session(&session("src", SessionState::Idle, 1)).expect("source");
    store.attachment_insert(&attachment("att1", "h1", 1)).expect("attachment");
    let events = [
        SessionEventKind::TitleChanged("first".to_owned()),
        SessionEventKind::QueueChanged(dirigent_types::QueueState::default()),
        SessionEventKind::StateChanged(SessionState::Running),
    ];
    store.append_events(&source, &events[..1]).expect("seed");

    let fork = session("fork", SessionState::Idle, 2);
    store.create_fork(&fork, &events, Some("replay"), &[AttachmentId::new("att1")]).expect("create fork");
    let loaded = store.load_events(&fork.id).expect("events");
    assert_eq!(
        loaded,
        vec![events[0].clone(), events[2].clone()],
        "non-logged events are skipped, order kept"
    );
    assert_eq!(store.pending_context(&fork.id).expect("context"), Some("replay".to_owned()));
    assert!(store.attachment_sha_in_use("h1").expect("linked"));

    store.clear_pending_context(&fork.id).expect("clear context");
    assert_eq!(store.pending_context(&fork.id).expect("context"), None);

    let duplicate = session("fork", SessionState::Idle, 3);
    let err = store.create_fork(&duplicate, &events, Some("x"), &[]);
    assert!(err.is_err(), "duplicate id must fail");
    assert_eq!(store.load_events(&fork.id).expect("events").len(), 2, "failed fork wrote no events");
    assert_eq!(store.get_session(&fork.id).expect("get").expect("row").updated_at_ms, 2);

    let half = session("half", SessionState::Idle, 4);
    let err = store.create_fork(&half, &events, None, &[AttachmentId::new("ghost")]);
    assert!(matches!(err, Err(StoreError::NotFound(_))), "unknown attachment must fail");
    assert!(store.get_session(&half.id).expect("get").is_none(), "failed fork left a session row");
    assert!(store.load_events(&half.id).expect("events").is_empty(), "failed fork left events");
}

// 8. delete_session_full removes queue and links, returns a hash only when no other row has it; unknown id.
#[test]
fn delete_full_reports_only_unused_hashes() {
    let (dir, store) = store();
    for id in ["one", "two"] {
        store.insert_session(&session(id, SessionState::Idle, 1)).expect("session");
    }
    store.attachment_insert(&attachment("shared", "same", 1)).expect("shared");
    store.attachment_insert(&attachment("solo", "alone", 1)).expect("solo");
    store.attachment_insert(&attachment("twin", "same", 1)).expect("twin");
    let one = SessionId::new("one");
    store.attachment_link(&[AttachmentId::new("shared"), AttachmentId::new("solo")], &one).expect("link one");
    store.attachment_link(&[AttachmentId::new("twin")], &SessionId::new("two")).expect("link two");
    store.queue_push(&one, &queued("q", "pending")).expect("queue");

    store.append_events(&one, &[SessionEventKind::TitleChanged("kept?".to_owned())]).expect("event");
    let unused = store.delete_session_full(&one).expect("delete one");
    let conn = raw(&dir);
    for table in ["queue_items", "attachment_refs", "events"] {
        let left: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table} WHERE session_id = 'one'"), [], |row| {
                row.get(0)
            })
            .expect("count");
        assert_eq!(left, 0, "{table} kept rows of the deleted session");
    }
    assert_eq!(unused, vec!["alone".to_owned()], "'same' is still named by the twin row");
    assert!(store.queue_load(&one).is_err(), "deleted session is gone");
    assert!(store.get_session(&one).expect("get").is_none());
    assert!(store.attachment_get(&AttachmentId::new("solo")).expect("get").is_none());

    let missing = store.delete_session_full(&SessionId::new("nope"));
    assert!(matches!(missing, Err(StoreError::SessionNotFound(_))));
}

// 9. Queue: positions, 50-item cap, update, remove, reorder permutation check, paused flag, cascade.
#[test]
fn queue_positions_cap_reorder_and_cascade() {
    let (_dir, store) = store();
    let id = SessionId::new("s");
    store.insert_session(&session("s", SessionState::Idle, 1)).expect("insert");
    for n in 0..QUEUE_CAP {
        store.queue_push(&id, &queued(&format!("q{n}"), "x")).expect("push");
    }
    assert!(matches!(store.queue_push(&id, &queued("extra", "x")), Err(StoreError::Conflict(_))));

    store.queue_update(&id, &queued("q0", "edited")).expect("update");
    store.queue_remove(&id, &QueueItemId::new("q1")).expect("remove");
    let items = store.queue_load(&id).expect("load").items;
    assert_eq!(items.len(), QUEUE_CAP - 1);
    assert_eq!(items[0].text, "edited");
    assert_eq!(items[1].id, QueueItemId::new("q2"));

    let mut order: Vec<QueueItemId> = items.iter().map(|m| m.id.clone()).collect();
    order.reverse();
    store.queue_reorder(&id, &order).expect("reorder");
    assert_eq!(
        store.queue_load(&id).expect("load").items.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        order
    );
    let short = order[1..].to_vec();
    assert!(matches!(store.queue_reorder(&id, &short), Err(StoreError::Conflict(_))));
    let dup = vec![order[0].clone(); order.len()];
    assert!(matches!(store.queue_reorder(&id, &dup), Err(StoreError::Conflict(_))));

    store.queue_set_paused(&id, true).expect("pause");
    assert!(store.queue_load(&id).expect("load").paused);
    store.queue_clear(&id).expect("clear");
    assert_eq!(store.queue_load(&id).expect("load").items.len(), 0);

    store.queue_push(&id, &queued("again", "y")).expect("push");
    store.delete_session(&id).expect("delete");
    assert!(matches!(store.queue_load(&id), Err(StoreError::SessionNotFound(_))));
}

// 10. Attachments: insert, get, idempotent link, gc removes only old unreferenced rows and reports orphan hashes once.
#[test]
fn attachments_link_and_gc() {
    let (_dir, store) = store();
    let s = SessionId::new("s");
    store.insert_session(&session("s", SessionState::Idle, 1)).expect("insert");
    store.attachment_insert(&attachment("old-free", "dead", 10)).expect("old free");
    store.attachment_insert(&attachment("old-free2", "dead", 10)).expect("old free2");
    store.attachment_insert(&attachment("old-linked", "kept", 10)).expect("old linked");
    store.attachment_insert(&attachment("new-free", "fresh", 1_000)).expect("new free");

    let got = store.attachment_get(&AttachmentId::new("old-linked")).expect("get").expect("row");
    assert_eq!(got.meta.kind, AttachmentKind::Text);
    assert_eq!(got.sha256, "kept");

    store.attachment_link(&[AttachmentId::new("old-linked")], &s).expect("link");
    store.attachment_link(&[AttachmentId::new("old-linked")], &s).expect("link again");
    assert!(matches!(store.attachment_link(&[AttachmentId::new("ghost")], &s), Err(StoreError::NotFound(_))));

    let orphans = store.attachment_gc(100).expect("gc");
    assert_eq!(orphans, vec!["dead".to_owned()], "reported once, though two rows shared it");
    assert!(store.attachment_get(&AttachmentId::new("old-free")).expect("get").is_none());
    assert!(
        store.attachment_get(&AttachmentId::new("old-linked")).expect("get").is_some(),
        "linked row kept"
    );
    assert!(
        store.attachment_get(&AttachmentId::new("new-free")).expect("get").is_some(),
        "too new to collect"
    );
    assert_eq!(store.attachment_gc(100).expect("gc again").len(), 0);
}

// 11. list_sessions_by with 10,000 rows takes under 100 ms (release only).
#[test]
#[cfg_attr(debug_assertions, ignore = "timing test; run with --release -- --ignored")]
fn list_by_archived_is_fast_at_ten_thousand_rows() {
    let (dir, store) = store();
    let conn = raw(&dir);
    conn.execute_batch("BEGIN").expect("begin");
    for n in 0..10_000 {
        conn.execute(
            "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms, archived_at_ms)
             VALUES (?1, 'a', 't', '/w', '{\"state\":\"idle\"}', 'idle', 1, ?2, ?3)",
            rusqlite::params![format!("s{n}"), n, if n % 2 == 0 { Some(n) } else { None }],
        )
        .expect("row");
    }
    conn.execute_batch("COMMIT").expect("commit");
    let started = std::time::Instant::now();
    let archived = store.list_sessions_by(true).expect("list");
    let elapsed = started.elapsed();
    assert_eq!(archived.len(), 5_000);
    assert!(elapsed.as_millis() < 100, "took {elapsed:?}");
}

// PRT7: extras events are folded into the stored detail, and later capability patches keep them.
#[test]
fn apply_detail_events_keeps_extras_across_patches() {
    let (_dir, store) = store();
    let s = SessionId::new("extras");
    store.insert_session(&session("extras", SessionState::Idle, 1)).expect("insert");
    let job = dirigent_types::ScheduledJob {
        id: "hb-1".into(),
        name: None,
        schedule: "every 1h".into(),
        prompt: "beat".into(),
        status: dirigent_types::ScheduleStatus::Active,
        delivery: Some(dirigent_types::ScheduleDelivery::Steer),
        owner: None,
        next_run_at_ms: None,
        last_run_at_ms: None,
        run_count: 0,
        last_error: None,
    };
    store.apply_detail_events(&s, &[SessionEventKind::HeartbeatUpdated(Some(job.clone()))]).expect("apply");
    store
        .put_detail(
            &s,
            &DetailPatch { capabilities: Some(AgentCapabilities::default()), ..DetailPatch::default() },
        )
        .expect("patch");
    assert_eq!(store.get_detail(&s).expect("detail").heartbeat, Some(job));
    assert!(matches!(
        store.apply_detail_events(&SessionId::new("ghost"), &[]),
        Err(StoreError::SessionNotFound(_))
    ));
}
