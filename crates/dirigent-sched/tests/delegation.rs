//! Acceptance tests 1 to 9 of CO3 (delegation service), with the fake spawner and a clock that never moves by itself.
//! Test 10 of the section is a mutation (skip the cycle check in `guard.rs`, test 5 must fail); it was not run under
//! fast mode. The race and lifetime tests are in `delegation_race.rs`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/env.rs"]
mod env;
#[path = "support/fake_spawner.rs"]
mod fake_spawner;

use dirigent_sched::delegation::{DelegationOutcome, MAX_EXCERPT_CHARS, Published};
use dirigent_sched::error::{DelegationError, OrchError};
use dirigent_sched::spawn::{SandboxFailure, SpawnError, StopReason};
use dirigent_types::{
    Actor, MessageId, OrchEvent, Origin, SessionEventKind, SessionState, StopReason as TurnStop,
    TranscriptItem, UserId,
};
use env::Env;

fn turn_ended() -> SessionEventKind {
    SessionEventKind::TurnEnded { stop_reason: TurnStop::EndTurn }
}

fn progress_of(item: Published) -> dirigent_types::DelegationProgress {
    match item {
        Published::Progress(_, OrchEvent::DelegationProgress { progress, .. }) => progress,
        other => panic!("expected a progress event, got {other:?}"),
    }
}

/// Test 1: one spawn with the agent origin, a `DelegationId`, one `delegated` audit row.
#[tokio::test]
async fn start_spawns_once_with_agent_origin_and_audits() {
    let env = Env::new();
    let (id, parent, _child) = env.start_basic().await;
    let spawns = env.spawner.spawns();
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].origin, Origin::Agent { session: parent.clone(), delegation: Some(id.clone()) });
    assert_eq!(spawns[0].parent, parent);
    let audit = env.audit();
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (audit[0].0.as_str(), audit[0].1.as_str(), audit[0].2.as_str()),
        ("delegated", "session", "p")
    );
    assert_eq!(audit[0].3, id.as_str());
    assert!(!audit[0].4.to_string().contains("do the work"), "the prompt never reaches the audit log");
    let row = env.store.orch().delegation_row(&id).unwrap().expect("row");
    assert_eq!(row.state, SessionState::Running);
    assert_eq!(row.child.as_ref().map(dirigent_types::SessionId::as_str), Some("child-1"));
}

/// Test 2: three turns, three progress events with increasing turns and the injected clock's time; no summary yet.
#[tokio::test]
async fn progress_events_count_turns_and_nothing_reaches_the_parent_early() {
    let mut env = Env::new();
    let (_id, _parent, child) = env.start_basic().await;
    let mut seen = Vec::new();
    for step in 0..3 {
        env.clock.advance_ms(500);
        env.spawner.emit(&child, turn_ended()).await;
        seen.push(progress_of(env.next().await));
        assert_eq!(seen[step].updated_at_ms, 1_000 + 500 * (i64::try_from(step).unwrap() + 1));
    }
    assert_eq!(seen.iter().map(|p| p.turns).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert!(env.rx.try_recv().is_err(), "no summary and no extra event before the end");
}

/// Test 3: a 1,000-character message (with a key-shaped value built at run time) is cut and redacted.
#[tokio::test]
async fn long_messages_are_cut_to_240_characters_and_redacted() {
    let mut env = Env::new();
    let (_id, _parent, child) = env.start_basic().await;
    let key = format!("{}{}", "sk-", "Ab3".repeat(14));
    for (n, pad) in [(0, 100), (1, 215)] {
        let text = format!("{} {key} {}", "x".repeat(pad), "y".repeat(1000 - pad - key.len() - 2));
        let item = TranscriptItem::AgentMessage { id: MessageId::new(format!("m{n}")), text };
        env.spawner.emit(&child, SessionEventKind::ItemAdded(item)).await;
        let excerpt = progress_of(env.next().await).last_message_excerpt.expect("excerpt");
        assert!(excerpt.chars().count() <= MAX_EXCERPT_CHARS, "{} chars", excerpt.chars().count());
        assert!(!excerpt.contains("sk-"), "a cut key must not leak either: {excerpt}");
        assert!(excerpt.contains("[redacted]"), "the key is replaced before the cut: {excerpt}");
    }
}

/// Test 4: the child finishes: exactly one summary with `done`, and the forwarder is gone.
#[tokio::test]
async fn a_finished_child_gives_exactly_one_done_summary() {
    let mut env = Env::new();
    let (id, parent, child) = env.start_basic().await;
    env.spawner.emit(&child, turn_ended()).await;
    env.spawner.emit(&child, SessionEventKind::StateChanged(SessionState::Idle)).await;
    let (_progress, summary) = env.until_summary().await;
    assert_eq!(
        (summary.outcome, summary.turns, &summary.parent, &summary.delegation),
        (DelegationOutcome::Done, 1, &parent, &id)
    );
    env.wait_no_forwarders().await;
    assert!(env.rx.try_recv().is_err(), "one summary only");
    let row = env.store.orch().delegation_row(&id).unwrap().expect("row");
    assert!(row.ended_at_ms.is_some());
}

/// Test 5: a target equal to an ancestor is a cycle; nothing is spawned.
#[tokio::test]
async fn delegating_to_an_ancestor_is_a_cycle() {
    let env = Env::new();
    env.add_session("p1", "agent-x", None);
    let p2 = env.add_session("p2", "agent-y", Some("p1"));
    let result = env.svc.start(Env::request(&p2, "agent-x")).await;
    assert_eq!(result, Err(OrchError::Delegation(DelegationError::Cycle)));
    assert_eq!(env.spawner.spawns().len(), 0);
}

/// Test 6: at the default depth of 1, a chain that already contains a delegation
/// child may not delegate further (the cap is configurable, see `with_depth`).
#[tokio::test]
async fn a_chain_at_default_depth_is_too_deep() {
    let env = Env::new();
    env.add_session("p1", "agent-1", None);
    env.add_session("p2", "agent-2", Some("p1"));
    let p3 = env.add_session("p3", "agent-3", Some("p2"));
    let result = env.svc.start(Env::request(&p3, "agent-a")).await;
    assert_eq!(result, Err(OrchError::Delegation(DelegationError::TooDeep { max: 1 })));
    assert_eq!(env.spawner.spawns().len(), 0);
}

/// Test 7: an engaged halt refuses the start.
#[tokio::test]
async fn an_engaged_halt_refuses_the_start() {
    let env = Env::new();
    let parent = env.add_session("p", "agent-p", None);
    env.halt.engage();
    let result = env.svc.start(Env::request(&parent, "agent-a")).await;
    assert_eq!(result, Err(OrchError::Delegation(DelegationError::Halted)));
    assert_eq!(env.spawner.spawns().len(), 0);
}

/// Test 8: an agent cannot stop what it did not create; the user can, with `StopReason::User`.
#[tokio::test]
async fn only_the_creator_and_the_user_can_stop() {
    let mut env = Env::new();
    let (id, parent, child) = env.start_basic().await;
    let other = env.add_session("other", "agent-o", None);
    for stranger in [Actor::Session(child.clone()), Actor::Session(other)] {
        assert_eq!(env.svc.stop(&id, stranger).await, Err(OrchError::Forbidden));
    }
    assert_eq!(env.spawner.stops().len(), 0);
    env.svc.stop(&id, Actor::User(UserId::new("u1"))).await.expect("user stops");
    assert_eq!(env.spawner.stops(), vec![(child.clone(), StopReason::User)]);
    let (_, summary) = env.until_summary().await;
    assert_eq!((summary.outcome, summary.parent), (DelegationOutcome::Stopped, parent));
    let audit = env.audit();
    assert_eq!(audit.last().map(|a| (a.0.as_str(), a.1.as_str())), Some(("stopped", "user")));
}

/// Test 9: a failed spawn is recorded (`failed`, audit with the code) and returned.
#[tokio::test]
async fn a_failed_spawn_is_recorded_and_returned() {
    let env = Env::new();
    let parent = env.add_session("p", "agent-p", None);
    env.spawner.fail_next_spawn(SpawnError::Sandbox(SandboxFailure::Unavailable));
    let result = env.svc.start(Env::request(&parent, "agent-a")).await;
    assert_eq!(result, Err(OrchError::SandboxUnavailable));
    let conn = rusqlite::Connection::open(&env.path).unwrap();
    let (state, ended): (String, Option<i64>) = conn
        .query_row("SELECT state, ended_at FROM delegations", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert!(state.contains("failed") && ended.is_some(), "row: {state} {ended:?}");
    let audit = env.audit();
    let actions: Vec<_> = audit.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(actions, vec!["delegated", "failed"]);
    assert_eq!(audit[1].4["code"], "sandbox_unavailable");
    env.wait_no_forwarders().await;
}
