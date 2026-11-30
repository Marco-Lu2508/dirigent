//! CV-05 acceptance tests: the ACP client maps usage, commands, title and compaction of the fake agent.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_acp::AcpSession;
use dirigent_types::{CompactionStatus, SessionEventKind, Transcript, TranscriptItem, compaction_command};
use serde_json::{Value, json};
use support::acp::{drain, fake_agent_config, scenario, updates, within, write_scenario};

/// Starts the scenario, runs the prompts and returns every event mapped, in order.
async fn run(script: &std::path::Path, prompts: &[&str]) -> (AcpSession, Vec<SessionEventKind>) {
    let dir = tempfile::tempdir().unwrap();
    let (session, mut rx) =
        AcpSession::start(fake_agent_config(dir.path(), Some(script))).await.expect("starts");
    let mut events = updates(&drain(&mut rx).await);
    for text in prompts {
        session.prompt((*text).to_owned()).await.expect("prompt");
        events.extend(updates(&drain(&mut rx).await));
    }
    (session, events)
}

fn usage_events(events: &[SessionEventKind]) -> Vec<&dirigent_types::ContextUsage> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::UsageUpdated(u) => Some(u),
            _ => None,
        })
        .collect()
}

fn usage_scenario(dir: &std::path::Path, used: u64, cost: Option<Value>) -> std::path::PathBuf {
    let mut usage = json!({"used": used, "size": 1000});
    if let Some(cost) = cost {
        usage["cost"] = cost;
    }
    write_scenario(
        dir,
        "usage.json",
        &json!({"chunk_delay_ms": 0, "prompts": [{"steps": [{"usage": usage}]}]}),
    )
}

/// Test 1: exact numbers; `used: 0` gives nothing; cost 0.42 USD is 420000 micros.
#[tokio::test]
async fn t1_usage_numbers_zero_and_cost() {
    within(async {
        let (session, events) = run(&scenario("p1_context.json"), &["usage"]).await;
        let usage = usage_events(&events);
        assert_eq!(usage.len(), 1);
        assert_eq!((usage[0].used, usage[0].size, usage[0].cost.clone()), (1234, 200_000, None));
        session.shutdown().await;

        let dir = tempfile::tempdir().unwrap();
        let (session, events) = run(&usage_scenario(dir.path(), 0, None), &["x"]).await;
        assert!(usage_events(&events).is_empty(), "used 0 must give no event: {events:?}");
        session.shutdown().await;

        let script = usage_scenario(dir.path(), 5, Some(json!({"amount": 0.42, "currency": "USD"})));
        let (session, events) = run(&script, &["x"]).await;
        let cost = usage_events(&events)[0].cost.clone().expect("cost");
        assert_eq!((cost.amount_micros, cost.currency.as_str()), (420_000, "USD"));
        session.shutdown().await;
    })
    .await;
}

/// Test 2: the command list maps to `CommandsChanged`, and the compaction command is found in it.
#[tokio::test]
async fn t2_commands_and_compaction_command() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(
            dir.path(),
            "cmds.json",
            &json!({"chunk_delay_ms": 0, "commands": [
                {"name": "init", "description": "Create", "input_hint": "path"},
                {"name": "compact", "description": "Compact the context"}
            ], "prompts": [{"steps": [{"message": "ok"}]}]}),
        );
        let (session, events) = run(&script, &[]).await;
        let commands = events
            .iter()
            .find_map(|e| match e {
                SessionEventKind::CommandsChanged(c) => Some(c.clone()),
                _ => None,
            })
            .expect("CommandsChanged");
        assert_eq!(commands[0].name, "init");
        assert_eq!(commands[0].input_hint.as_deref(), Some("path"));
        assert_eq!(compaction_command(&commands).map(|c| c.name.as_str()), Some("compact"));
        session.shutdown().await;
    })
    .await;
}

/// Test 3: a title becomes `TitleChanged`; a blank one gives nothing.
#[tokio::test]
async fn t3_title_and_blank_title() {
    within(async {
        let (session, events) = run(&scenario("p1_title.json"), &["hi"]).await;
        let titles: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                SessionEventKind::TitleChanged(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Fix login bug", "Renamed run"]);
        session.shutdown().await;

        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(
            dir.path(),
            "blank.json",
            &json!({"chunk_delay_ms": 0, "title": "   ", "prompts": [{"steps": [{"title": ""}, {"message": "ok"}]}]}),
        );
        let (session, events) = run(&script, &["hi"]).await;
        assert!(!events.iter().any(|e| matches!(e, SessionEventKind::TitleChanged(_))), "{events:?}");
        session.shutdown().await;
    })
    .await;
}

/// Test 4: `/compact` gives `InProgress` then `Completed` with the summary; folded it is one item.
#[tokio::test]
async fn t4_compaction_in_progress_then_completed() {
    within(async {
        let (session, events) = run(&scenario("p1_context.json"), &["/compact"]).await;
        let statuses: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                SessionEventKind::ItemAdded(TranscriptItem::Compaction(c)) => {
                    Some((c.id.to_string(), c.status, c.summary.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            statuses,
            [
                ("c1".to_owned(), CompactionStatus::InProgress, None),
                ("c1".to_owned(), CompactionStatus::Completed, Some("Summary.".to_owned())),
            ]
        );
        let mut transcript = Transcript::new();
        for event in &events {
            transcript.apply(event);
        }
        let items: Vec<_> =
            transcript.items.iter().filter(|i| matches!(i, TranscriptItem::Compaction(_))).collect();
        assert_eq!(items.len(), 1);
        session.shutdown().await;
    })
    .await;
}

/// Test 6: `capabilities().resume_session` follows `sessionCapabilities.resume`.
#[tokio::test]
async fn t6_resume_capability() {
    within(async {
        let (session, _) = run(&scenario("p1_context.json"), &[]).await;
        assert!(session.capabilities().resume_session);
        session.shutdown().await;
        let (session, _) = run(&scenario("streaming.json"), &[]).await;
        assert!(!session.capabilities().resume_session);
        session.shutdown().await;
    })
    .await;
}
