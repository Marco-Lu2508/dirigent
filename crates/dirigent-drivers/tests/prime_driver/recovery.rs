//! Tests 6–10 and 20: dropped connection, new generation, reconnect deadline, rebinding, resume, no gap around
//! attach.

use std::time::Duration;

use dirigent_drivers::StartSession;
use dirigent_fake_prime::{Fault, Scenario};
use dirigent_types::{AgentBinding, NoticeLevel, SessionEventKind, SessionState, TranscriptItem};
use serde_json::json;

use crate::support::{Rig, Session, project, rig, scenario, turn};

fn notice(event: &SessionEventKind, level: NoticeLevel) -> bool {
    matches!(event, SessionEventKind::ItemAdded(TranscriptItem::Notice { level: l, .. }) if *l == level)
}

async fn idle_session(rig: &Rig) -> Session {
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session
}

/// 6. Dropping every connection mid-turn gives a warning and a re-attach with `resumeCursor`; the folded
///    transcript equals the fake's, with nothing lost and nothing doubled.
#[tokio::test]
async fn dropped_connection_mid_turn_catches_up() {
    let script = vec![
        json!({"type": "agent_start"}),
        json!({"type": "message_start", "message": {"role": "user", "content": "{text}", "timestamp": 1000}}),
        json!({"type": "message_end", "message": {"role": "user", "content": "{text}", "timestamp": 1000}}),
        json!({"type": "message_start", "message": {"role": "assistant", "content": ""}, "delayMs": 300}),
        json!({"type": "message_end", "message": {"role": "assistant", "content": "lost part", "timestamp": 1001}}),
        json!({"type": "message_start", "message": {"role": "assistant", "content": ""}, "delayMs": 1500}),
        json!({"type": "message_end", "message": {"role": "assistant", "content": "after the drop", "timestamp": 1002}}),
        json!({"type": "agent_end", "messages": []}),
    ];
    let rig = rig(scenario(vec![script]));
    let mut session = idle_session(&rig).await;
    session.prompt("go").await.expect("prompt");
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.fake.fault(Fault::DropConnections).await;
    session.until(|e| notice(e, NoticeLevel::Warning)).await;
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    session.until_state(&SessionState::Idle).await;
    let attaches = rig.received("attach");
    assert_eq!(attaches.len(), 2, "one re-attach: {attaches:?}");
    assert!(attaches[1]["resumeCursor"]["generation"].is_string(), "{}", attaches[1]);
    let handle = session.bound_handle();
    assert_eq!(project(&session.log), rig.truth(&handle).await);
    assert_eq!(project(&session.log), ["user:go", "agent:lost part", "agent:after the drop"]);
    rig.finish();
}

/// 7. A restart with a new event generation is caught up from the snapshot; later turns of the new generation
///    are mapped, and the transcript still equals the fake's.
#[tokio::test]
async fn new_generation_catches_up_from_the_snapshot() {
    let rig = rig(scenario(vec![turn("one", 1000, 0), turn("two", 2000, 0)]));
    let mut session = idle_session(&rig).await;
    session.prompt("first").await.expect("prompt");
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    session.until_state(&SessionState::Idle).await;
    rig.fake.fault(Fault::Restart { new_generation: true }).await;
    session.until(|e| notice(e, NoticeLevel::Warning)).await;
    session.until(|e| matches!(e, SessionEventKind::AgentBound(_))).await;
    session.prompt("second").await.expect("prompt after the restart");
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    let attaches = rig.received("attach");
    assert_eq!(attaches.len(), 2);
    assert_ne!(attaches[1]["resumeCursor"]["generation"], json!(""), "{}", attaches[1]);
    let handle = session.bound_handle();
    assert_eq!(project(&session.log), rig.truth(&handle).await);
    assert_eq!(project(&session.log), ["user:first", "agent:one", "user:second", "agent:two"]);
    rig.finish();
}

/// 8. A daemon gone for longer than the reconnect deadline: warning, then `Notice(Error)` and `Failed`, and the
///    channel ends.
#[tokio::test]
async fn reconnect_deadline_fails_the_session() {
    let rig = rig(Scenario::default());
    let mut session = idle_session(&rig).await;
    let Rig { fake, driver: _driver, cwd: _cwd } = rig;
    let started = std::time::Instant::now();
    fake.stop();
    session.until(|e| notice(e, NoticeLevel::Warning)).await;
    session.until(|e| notice(e, NoticeLevel::Error)).await;
    assert!(started.elapsed() >= Duration::from_secs(2), "not before the deadline");
    let failed = session.next().await.expect("Failed");
    assert!(matches!(failed, SessionEventKind::StateChanged(SessionState::Failed { .. })), "{failed:?}");
    assert!(session.next().await.is_none(), "the channel ends");
}

/// 9. `session_binding` makes the driver attach to the new worker id and report a new `AgentBound`; prompts then
///    go to the new id.
#[tokio::test]
async fn rebinding_attaches_to_the_new_worker() {
    let rig = rig(Scenario::default());
    let mut session = idle_session(&rig).await;
    let old = session.bound_handle();
    rig.fake.fault(Fault::Rebind { active_session_id: old.clone() }).await;
    let new = format!("{old}r");
    session
        .until(|e| matches!(e, SessionEventKind::AgentBound(b) if b.handle.as_deref() == Some(new.as_str())))
        .await;
    assert_eq!(rig.received("attach").last().unwrap()["activeSessionId"], new);
    session.prompt("after").await.expect("prompt");
    assert_eq!(rig.received("prompt")[0]["activeSessionId"], new);
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    rig.finish();
}

/// 10a. Resuming a binding whose worker is gone reopens the file with `create {sessionPath}`, then goes `Idle`
///      after exactly one notice.
#[tokio::test]
async fn resume_with_an_unknown_handle_reopens_the_file() {
    let rig = rig(Scenario::default());
    let mut params = StartSession::new(rig.cwd.path());
    params.resume = Some(AgentBinding {
        agent_session_id: "00000000-0000-7000-8000-0000000000aa".to_owned(),
        handle: Some("0000000000aa".to_owned()),
        resume_path: Some("/agent/sessions/old.jsonl".to_owned()),
        cursor: None,
    });
    let mut session = rig.start_with(params).await;
    session.until_state(&SessionState::Idle).await;
    let creates = rig.received("create");
    assert_eq!(creates.len(), 1);
    assert_eq!(creates[0]["sessionPath"], "/agent/sessions/old.jsonl");
    assert_eq!(creates[0]["config"]["cwd"], rig.cwd.path().display().to_string());
    let notices = session.log.iter().filter(|e| notice(e, NoticeLevel::Info)).count();
    assert_eq!(notices, 1);
    assert_eq!(session.bound_handle(), "000000000001");
    rig.finish();
}

/// 10b. When another worker already holds the file, `session_already_active` names it and the driver attaches
///      there.
#[tokio::test]
async fn resume_attaches_to_the_already_active_worker() {
    let rig = rig(Scenario::default());
    let first = idle_session(&rig).await;
    let bound = first
        .log
        .iter()
        .rev()
        .find_map(|e| match e {
            SessionEventKind::AgentBound(b) => Some(b.clone()),
            _ => None,
        })
        .unwrap();
    let mut params = StartSession::new(rig.cwd.path());
    params.resume =
        Some(AgentBinding { handle: Some("deadbeef0000".to_owned()), cursor: None, ..bound.clone() });
    let mut second = rig.start_with(params).await;
    second.until_state(&SessionState::Idle).await;
    assert_eq!(second.bound_handle(), bound.handle.unwrap());
    let attaches = rig.received("attach");
    assert_eq!(attaches.last().unwrap()["activeSessionId"], "000000000001");
    assert_eq!(rig.received("create").len(), 2, "one create, one refused reopen");
    rig.finish();
}

/// 20. An event sent right after the attach response is mapped exactly once; one numbered at or below the
///     snapshot's last sequence is dropped.
#[tokio::test]
async fn no_gap_and_no_double_around_attach() {
    let rig = rig(Scenario::default());
    let child = |id: &str| json!({"type": "rlm_child_update", "child": {"id": id, "activeSessionId": "w", "status": "running", "durationMs": 0}});
    rig.fake.fault(Fault::AroundNextAttach { fresh: child("fresh"), stale: child("stale") }).await;
    let mut session = idle_session(&rig).await;
    let seen = |session: &Session, id: &str| {
        session
            .log
            .iter()
            .filter(|e| matches!(e, SessionEventKind::SubagentsUpdated { changed, .. } if changed.iter().any(|c| c.id == id)))
            .count()
    };
    session.prompt("hello").await.expect("prompt");
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    assert_eq!(seen(&session, "fresh"), 1, "{:?}", session.log);
    assert_eq!(seen(&session, "stale"), 0);
    rig.finish();
}
