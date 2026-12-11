//! Acceptance tests 4-9 of the ACP driver: permissions, cancel, crash, close, isolation and start failure.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::support::acp::{scenario, within};
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, StartSession};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{PermissionResolution, SessionEventKind, SessionState, StopReason};
use tokio::time::timeout;

use super::{EVENT_WAIT, driver_for, fake_driver, is_idle, next, send, send_prompt, start, until};

/// Test 4: a permission request is announced, the answer resolves it, and the turn completes.
#[tokio::test]
async fn t4_permission_request_is_answered_and_turn_completes() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(Some(&scenario("permission.json"))), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        send_prompt(&handle, "permit").await.unwrap();
        let before = until(&mut handle, |k| {
            matches!(k, SessionEventKind::StateChanged(SessionState::AwaitingPermission))
        })
        .await;
        assert!(
            before
                .iter()
                .any(|k| matches!(k, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(_))))
        );
        let request_id = before
            .iter()
            .find_map(|k| match k {
                SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request)) => {
                    Some(request.id.clone())
                }
                _ => None,
            })
            .expect("permission request is announced");

        send(
            &handle,
            SessionCommand::AnswerPermission {
                request_id: request_id.clone(),
                option_id: Some("allow".to_owned()),
                reply: tokio::sync::oneshot::channel().0,
            },
        )
        .await;
        let after = until(&mut handle, is_idle).await;

        let resolved = after
            .iter()
            .position(|k| {
                *k == SessionEventKind::PermissionResolved {
                    id: request_id.clone(),
                    resolution: PermissionResolution::Selected { option_id: "allow".to_owned() },
                }
            })
            .expect("permission is resolved");
        let running = after
            .iter()
            .position(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Running)))
            .expect("turn runs again");
        assert!(resolved < running, "PermissionResolved must come before Running");
        assert!(after.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }));
    })
    .await;
}

/// Test 5: cancelling a slow turn ends it as cancelled, and the session is idle within one second.
#[tokio::test]
async fn t5_cancel_ends_slow_turn_within_one_second() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(Some(&scenario("cancel.json"))), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        send_prompt(&handle, "slow").await.unwrap();
        until(&mut handle, |k| matches!(k, SessionEventKind::StateChanged(SessionState::Running))).await;

        let started = Instant::now();
        send(&handle, SessionCommand::Cancel { reply: tokio::sync::oneshot::channel().0 }).await;
        let events = until(&mut handle, is_idle).await;
        assert!(started.elapsed() < Duration::from_secs(1), "cancel took {:?}", started.elapsed());
        assert!(events.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled }));
    })
    .await;
}

/// Test 6: a crashed agent yields an error notice and `Failed`, then the event channel closes.
#[tokio::test]
async fn t6_crash_reports_notice_and_failed_then_closes() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(Some(&scenario("crash.json"))), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        send_prompt(&handle, "go").await.unwrap();
        let events =
            until(&mut handle, |k| matches!(k, SessionEventKind::StateChanged(SessionState::Failed { .. })))
                .await;
        let count = events.len();
        assert!(matches!(
            &events[count - 2],
            SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Error, .. })
        ));
        let closed = timeout(EVENT_WAIT, handle.events.recv()).await.expect("channel closes in time");
        assert!(closed.is_none(), "no event may follow Failed");
    })
    .await;
}

/// Test 7: `Close` reports `Closed` and ends the channel, and the agent process is gone afterwards.
#[tokio::test]
async fn t7_close_terminates_agent_and_ends_session() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("agent.pid");
        // The shell records its own pid and execs the fake agent, so the recorded pid is the agent's pid.
        let args = vec![
            "-c".to_owned(),
            "echo $$ > \"$1\"; shift; exec \"$@\"".to_owned(),
            "sh".to_owned(),
            pid_file.display().to_string(),
            env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
        ];
        let mut handle = start(&driver_for("sh", args), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;
        let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();

        send(&handle, SessionCommand::Close).await;
        let events = until(&mut handle, |k| matches!(k, SessionEventKind::Closed)).await;
        assert_eq!(events[events.len() - 2], SessionEventKind::StateChanged(SessionState::Closed));
        let after = timeout(EVENT_WAIT, handle.events.recv()).await.expect("channel closes in time");
        assert!(after.is_none());
        assert!(!Path::new(&format!("/proc/{pid}")).exists(), "agent process {pid} is still running");
    })
    .await;
}

/// Test 8: a crash in one session leaves another session able to finish a prompt.
#[tokio::test]
async fn t8_crash_in_one_session_leaves_the_other_working() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut crashing = start(&fake_driver(Some(&scenario("crash.json"))), dir.path()).await;
        let mut healthy = start(&fake_driver(None), dir.path()).await;
        for handle in [&mut crashing, &mut healthy] {
            next(handle).await;
            next(handle).await;
        }

        send_prompt(&crashing, "go").await.unwrap();
        until(&mut crashing, |k| matches!(k, SessionEventKind::StateChanged(SessionState::Failed { .. })))
            .await;

        send_prompt(&healthy, "still alive").await.unwrap();
        let events = until(&mut healthy, is_idle).await;
        let text: String = events
            .iter()
            .filter_map(|k| match k {
                SessionEventKind::AgentMessageChunk { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "still alive");
        assert!(events.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }));
    })
    .await;
}

/// Test 9: a nonexistent executable makes `start_session` fail with `NotFound`.
#[tokio::test]
async fn t9_missing_executable_is_not_found() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let driver = driver_for("/nonexistent/dirigent-agent-binary", Vec::new());
        let result = driver.start_session(StartSession::new(dir.path())).await;
        assert!(matches!(result, Err(DriverError::NotFound(_))), "unexpected result: {result:?}");
    })
    .await;
}

/// Test 10 (turn-end barrier): cancelling while a permission is pending resolves the permission
/// *before* `TurnEnded` and `Idle` — the resolved event is part of the turn's tail, never after it.
#[tokio::test]
async fn t10_cancel_during_permission_resolves_before_idle() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(Some(&scenario("permission.json"))), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        send_prompt(&handle, "permit").await.unwrap();
        until(&mut handle, |k| matches!(k, SessionEventKind::StateChanged(SessionState::AwaitingPermission)))
            .await;

        let (reply, answer) = tokio::sync::oneshot::channel();
        send(&handle, SessionCommand::Cancel { reply }).await;
        assert_eq!(answer.await.expect("cancel is answered"), Ok(()), "the turn was really cancelled");
        let events = until(&mut handle, is_idle).await;

        let resolved = events
            .iter()
            .position(|k| {
                matches!(
                    k,
                    SessionEventKind::PermissionResolved { resolution: PermissionResolution::Cancelled, .. }
                )
            })
            .expect("the pending permission resolves as cancelled");
        let ended = events
            .iter()
            .position(|k| matches!(k, SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled }))
            .expect("turn ended cancelled");
        let idle = events.iter().position(is_idle).expect("idle follows");
        assert!(resolved < ended, "PermissionResolved ({resolved}) before TurnEnded ({ended}): {events:?}");
        assert!(ended < idle, "TurnEnded ({ended}) before Idle ({idle}): {events:?}");
    })
    .await;
}

/// Test 11 (honest acks): cancelling with no turn running answers `NoActiveTurn`, and answering an
/// unknown permission id answers `UnknownPermission` — never a silent Ok.
#[tokio::test]
async fn t11_idle_cancel_and_unknown_permission_are_refused() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(None), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        let (reply, answer) = tokio::sync::oneshot::channel();
        send(&handle, SessionCommand::Cancel { reply }).await;
        assert_eq!(
            answer.await.expect("cancel is answered"),
            Err(DriverError::NoActiveTurn),
            "an idle cancel must not report success"
        );

        let (reply, answer) = tokio::sync::oneshot::channel();
        send(
            &handle,
            SessionCommand::AnswerPermission {
                request_id: dirigent_types::PermissionRequestId::new("no-such-request"),
                option_id: Some("allow".to_owned()),
                reply,
            },
        )
        .await;
        assert!(
            matches!(answer.await.expect("answer is answered"), Err(DriverError::UnknownPermission(_))),
            "an unknown permission id must not report success"
        );
    })
    .await;
}

/// Test 12 (process-group kill): closing the session kills the agent's whole process group — the
/// grandchild the fake agent started (its `sh` loop) dies with the agent instead of surviving.
#[cfg(unix)]
#[tokio::test]
async fn t12_close_kills_the_agents_process_group() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let script = crate::support::acp::write_scenario(
            dir.path(),
            "grandchild.json",
            &serde_json::json!({
                "grandchild": { "pid_file": pid_file.display().to_string(), "marker": "dir10-group-test" }
            }),
        );
        let mut handle = start(&fake_driver(Some(&script)), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;
        let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        assert!(Path::new(&format!("/proc/{pid}")).exists(), "the grandchild is running before close");

        send(&handle, SessionCommand::Close).await;
        until(&mut handle, |k| matches!(k, SessionEventKind::Closed)).await;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Path::new(&format!("/proc/{pid}")).exists() {
            assert!(Instant::now() < deadline, "grandchild {pid} survived the session close");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
}
