//! HM-H5 acceptance tests: the Hermes driver against the fake Hermes and the fake agent (temp `HERMES_HOME`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod driver_support;

use std::time::{Duration, Instant};

use dirigent_drivers::hermes::ProfileFilter;
use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse, DriverError, SessionCommand};
use dirigent_types::{NoticeLevel, SessionEventKind, SessionState, StopReason};
use driver_support::{
    Fixture, agent_text, is_state, notices, prompt, scenario, until, viewers, viewers_gone, write_scenario,
};
use serde_json::json;

/// Test 1: a start emits `Starting` then `Idle`, and the viewer's argv is `-p <profile> acp`.
#[tokio::test]
async fn h5_1_start_emits_starting_idle_and_runs_the_profile_viewer() {
    let fx = Fixture::new(&["argv1"], false);
    let mut handle = fx.start(Some("argv1"), &scenario("hermes-basic.json")).await.unwrap();
    let events = until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    assert_eq!(
        events,
        vec![
            SessionEventKind::StateChanged(SessionState::Starting),
            SessionEventKind::StateChanged(SessionState::Idle),
        ]
    );
    assert_eq!(viewers("argv1").len(), 1, "one `-p argv1 acp` viewer runs");
    assert!(handle.capabilities.steer && handle.capabilities.subagents);
    assert!(handle.agent_session_id.is_some());
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// Test 2: `profiles = "all"` is one `hermes` driver that lists `default` and `coder`; a session picks its profile.
#[tokio::test]
async fn h5_2_one_driver_lists_profiles_and_sessions_choose_one() {
    let fx = Fixture::new(&["coder"], false);
    assert_eq!(fx.driver.info().id.as_str(), "hermes");
    let answer = fx.driver.agent_request(None, AgentRequest::Profiles).await.unwrap();
    let AgentResponse::Profiles(profiles) = answer else { panic!("not a profile list: {answer:?}") };
    let names: Vec<_> = profiles.iter().map(|p| (p.name.as_str(), p.is_default)).collect();
    assert_eq!(names, vec![("default", true), ("coder", false)]);

    let mut handle = fx.start(Some("coder"), &scenario("hermes-basic.json")).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    assert_eq!(viewers("coder").len(), 1, "the session runs `-p coder acp`");
    handle.commands.send(SessionCommand::Close).await.unwrap();

    let result = fx.start(Some("../escape"), &scenario("hermes-basic.json")).await;
    assert!(matches!(result, Err(DriverError::Rejected(_))), "unsafe profile names are refused");
    let only =
        Fixture::with_filter(&["coder", "other"], false, ProfileFilter::Only(vec!["coder".to_owned()]));
    let result = only.start(Some("other"), &scenario("hermes-basic.json")).await;
    assert!(matches!(result, Err(DriverError::Rejected(_))), "a profile outside the filter is refused");
}

/// Test 3: closing during a turn cancels it, reports the end and `Closed`, and leaves no viewer behind.
#[tokio::test]
async fn h5_3_close_during_a_turn_cancels_and_ends_the_viewer() {
    let fx = Fixture::new(&["close3"], false);
    let mut handle = fx.start(Some("close3"), &scenario("cancel.json")).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&handle, "slow please").await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Running)).await;
    let closing = Instant::now();
    handle.commands.send(SessionCommand::Close).await.unwrap();
    let events = until(&mut handle, |e| matches!(e, SessionEventKind::Closed)).await;
    // The turn sleeps 5 s unless `session/cancel` reaches it: a close that does not cancel waits out the 5 s limit.
    assert!(closing.elapsed() < Duration::from_secs(3), "close took {:?}", closing.elapsed());
    assert!(
        events.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled }),
        "{events:?}"
    );
    assert!(events.contains(&SessionEventKind::StateChanged(SessionState::Closed)));
    assert!(viewers_gone("close3", Duration::from_secs(5)).await, "the viewer process is gone");
}

/// Test 4: a viewer that dies mid-turn gives the warning notice and `Failed`.
#[tokio::test]
async fn h5_4_viewer_crash_warns_and_fails() {
    let fx = Fixture::new(&["crash4"], false);
    let mut handle = fx.start(Some("crash4"), &scenario("crash.json")).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&handle, "go").await.unwrap();
    let events =
        until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Failed { .. })))
            .await;
    let warnings: Vec<_> =
        notices(&events).into_iter().filter(|(level, _)| *level == NoticeLevel::Warning).collect();
    assert_eq!(warnings.len(), 1, "{events:?}");
    assert!(warnings[0].1.contains("may still be running in Hermes"));
    assert!(handle.events.recv().await.is_none(), "the event channel closes after Failed");
}

/// Test 5: Hermes' lost-turn error shows its `/discard` text once and the session returns to `Idle`.
#[tokio::test]
async fn h5_5_lost_turn_shows_the_discard_text_and_goes_idle() {
    let fx = Fixture::new(&["lost5"], false);
    let mut handle = fx.start(Some("lost5"), &scenario("hermes-lost-turn.json")).await.unwrap();
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&handle, "go").await.unwrap();
    let events = until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    let errors: Vec<_> =
        notices(&events).into_iter().filter(|(level, _)| *level == NoticeLevel::Error).collect();
    assert_eq!(errors.len(), 1, "{events:?}");
    assert!(errors[0].1.contains("/discard"));
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// Test 6: with a 2 s `initialize` and a warm spare, the second session starts in under a second; without one it
/// pays the whole delay.
#[tokio::test]
async fn h5_6_warm_spare_hides_the_slow_start() {
    for (warm, fast) in [(true, true), (false, false)] {
        let profile = if warm { "spare6a" } else { "spare6b" };
        let fx = Fixture::new(&[profile], warm);
        let slow = write_scenario(
            fx.cwd.path(),
            "slow-init.json",
            &json!({"chunk_delay_ms": 0, "initialize_delay_ms": 2000, "prompts": [{"steps": [
                {"message": "hello"}, {"end": "end_turn"}]}]}),
        );
        let first = Instant::now();
        let mut one = fx.start(Some(profile), &slow).await.unwrap();
        assert!(first.elapsed() >= Duration::from_millis(1900), "the first start pays the delay");
        until(&mut one, |e| is_state(e, &SessionState::Idle)).await;
        tokio::time::sleep(Duration::from_millis(3500)).await;
        let second = Instant::now();
        let mut two = fx.start(Some(profile), &slow).await.unwrap();
        let took = second.elapsed();
        until(&mut two, |e| is_state(e, &SessionState::Idle)).await;
        if fast {
            assert!(took < Duration::from_secs(1), "second start took {took:?}");
            prompt(&two, "hi").await.unwrap();
            let events = until(&mut two, |e| is_state(e, &SessionState::Idle)).await;
            assert_eq!(agent_text(&events), "hello", "the spare serves a working session");
        } else {
            assert!(took >= Duration::from_millis(1900), "without a spare the start takes {took:?}");
        }
        one.commands.send(SessionCommand::Close).await.unwrap();
        two.commands.send(SessionCommand::Close).await.unwrap();
    }
}

/// Test 7: crashing one session leaves another able to finish a prompt.
#[tokio::test]
async fn h5_7_a_crash_leaves_other_sessions_alone() {
    let fx = Fixture::new(&["iso7"], false);
    let mut doomed = fx.start(Some("iso7"), &scenario("crash.json")).await.unwrap();
    let mut healthy = fx.start(Some("iso7"), &scenario("hermes-basic.json")).await.unwrap();
    until(&mut doomed, |e| is_state(e, &SessionState::Idle)).await;
    until(&mut healthy, |e| is_state(e, &SessionState::Idle)).await;
    prompt(&doomed, "go").await.unwrap();
    until(&mut doomed, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Failed { .. }))).await;
    prompt(&healthy, "go").await.unwrap();
    let events = until(&mut healthy, |e| is_state(e, &SessionState::Idle)).await;
    assert!(events.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }));
    healthy.commands.send(SessionCommand::Close).await.unwrap();
}
