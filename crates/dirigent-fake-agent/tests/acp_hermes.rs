//! HM-H4 acceptance tests: the ACP client against the Hermes-flavoured scenarios of the fake agent.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::Path;
use std::time::Duration;

use dirigent_acp::{AcpError, AcpEvent, AcpSession, AcpSessionConfig, AgentCommand};
use dirigent_types::{
    NoticeLevel, SessionEventKind, StopReason, ToolCallStatus, ToolContent, Transcript, TranscriptItem,
};
use serde_json::json;
use support::acp::{
    drain, fake_agent_config, permission_request_id, scenario, until, updates, within, write_scenario,
};
use tokio::sync::mpsc;

/// Starts a session on the fake agent with a checked-in scenario.
async fn start(cwd: &Path, name: &str) -> (AcpSession, mpsc::Receiver<AcpEvent>) {
    AcpSession::start(fake_agent_config(cwd, Some(&scenario(name)))).await.expect("session starts")
}

/// Folds the session updates among `events` into a transcript, like the server does.
fn transcript(events: &[AcpEvent]) -> Transcript {
    let mut transcript = Transcript::new();
    for kind in updates(events) {
        transcript.apply(&kind);
    }
    transcript
}

fn agent_texts(transcript: &Transcript) -> Vec<String> {
    transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::AgentMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn tool_cards(transcript: &Transcript) -> Vec<&dirigent_types::ToolCall> {
    transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect()
}

fn notices(transcript: &Transcript) -> Vec<(NoticeLevel, String)> {
    transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::Notice { level, text } => Some((*level, text.clone())),
            _ => None,
        })
        .collect()
}

/// Test 1: two agent message ids give two items although the kind did not change; without ids the old rule holds.
#[tokio::test]
async fn h4_1_message_ids_split_items_and_missing_ids_keep_the_old_rule() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), "hermes-basic.json").await;
        assert_eq!(session.prompt("go".to_owned()).await.unwrap(), StopReason::EndTurn);
        let events = drain(&mut rx).await;
        let folded = transcript(&events);
        // `Reading the file now.` (msg-2) and `Done.` (m-basic-1) are separated by a tool call and a new id.
        assert_eq!(agent_texts(&folded), vec!["Reading the file now.", "Done."]);
        let thoughts =
            folded.items.iter().filter(|item| matches!(item, TranscriptItem::Thought { .. })).count();
        assert_eq!(thoughts, 1, "the thought of the reply stays its own item");

        // Two ids in a row, no tool call in between: still two items.
        let script = write_scenario(
            dir.path(),
            "ids.json",
            &json!({"chunk_delay_ms": 0, "prompts": [{"steps": [
                {"update": {"sessionUpdate": "agent_message_chunk", "messageId": "a", "content": {"type": "text", "text": "one"}}},
                {"update": {"sessionUpdate": "agent_message_chunk", "messageId": "b", "content": {"type": "text", "text": "two"}}},
                {"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "x"}}},
                {"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "y"}}}
            ]}]}),
        );
        let (second, mut rx2) =
            AcpSession::start(fake_agent_config(dir.path(), Some(&script))).await.unwrap();
        second.prompt("go".to_owned()).await.unwrap();
        let folded = transcript(&drain(&mut rx2).await);
        assert_eq!(agent_texts(&folded), vec!["one", "two", "xy"]);
        session.shutdown().await;
        second.shutdown().await;
    })
    .await;
}

/// A scenario whose permission request is about a call the agent never announced (as Hermes does).
fn unannounced_permission(dir: &Path) -> std::path::PathBuf {
    write_scenario(
        dir,
        "unannounced.json",
        &json!({"chunk_delay_ms": 0, "prompts": [{"steps": [
            {"permission": {"tool_call_id": "edit-approval-7", "title": "Edit src/lib.rs?", "options": [
                {"id": "once", "name": "Allow once", "kind": "allow_once"},
                {"id": "deny", "name": "Deny", "kind": "reject_once"}
            ], "on_reject": "end_turn"}},
            {"tool_update": {"id": "edit-approval-7", "status": "completed",
                "diff": {"path": "/work/src/lib.rs", "old_text": "a\n", "new_text": "b\n"}}},
            {"end": "end_turn"}
        ]}]}),
    )
}

/// Runs the unannounced scenario and answers the request with `option`; returns the folded transcript.
async fn answer_unannounced(dir: &Path, option: &str) -> Transcript {
    let script = unannounced_permission(dir);
    let (session, mut rx) = AcpSession::start(fake_agent_config(dir, Some(&script))).await.unwrap();
    let runner = session.clone();
    let turn = tokio::spawn(async move { runner.prompt("go".to_owned()).await });
    let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
    let id = permission_request_id(events.last().unwrap()).unwrap();
    session.answer_permission(&id, Some(option.to_owned())).unwrap();
    turn.await.unwrap().unwrap();
    events.extend(drain(&mut rx).await);
    session.shutdown().await;
    transcript(&events)
}

/// Test 2: the card comes first, completes on approval, fails on denial, and no second card appears.
#[tokio::test]
async fn h4_2_unannounced_permission_gets_a_card_that_completes_or_fails() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let approved = answer_unannounced(dir.path(), "once").await;
        let cards = tool_cards(&approved);
        assert_eq!(cards.len(), 1, "exactly one card: {:?}", approved.items);
        assert_eq!(cards[0].title, "Edit src/lib.rs?");
        assert_eq!(cards[0].status, ToolCallStatus::Completed);
        assert!(
            matches!(cards[0].content.as_slice(), [ToolContent::Diff { new_text, .. }] if new_text == "b\n")
        );
        let card_at = approved.items.iter().position(|i| matches!(i, TranscriptItem::ToolCall(_))).unwrap();
        let request_at =
            approved.items.iter().position(|i| matches!(i, TranscriptItem::PermissionRequest(_))).unwrap();
        assert!(card_at < request_at, "the card precedes the request");

        let denied = answer_unannounced(dir.path(), "deny").await;
        let cards = tool_cards(&denied);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].status, ToolCallStatus::Failed);
    })
    .await;
}

/// Test 2b: a call the agent announced keeps its single card and its diff.
#[tokio::test]
async fn h4_2b_announced_permission_keeps_one_card_with_its_diff() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), "hermes-permission.json").await;
        let runner = session.clone();
        let turn = tokio::spawn(async move { runner.prompt("edit".to_owned()).await });
        let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        let id = permission_request_id(events.last().unwrap()).unwrap();
        session.answer_permission(&id, Some("once".to_owned())).unwrap();
        turn.await.unwrap().unwrap();
        events.extend(drain(&mut rx).await);
        let folded = transcript(&events);
        let cards = tool_cards(&folded);
        assert_eq!(cards.len(), 1, "{:?}", folded.items);
        assert_eq!(cards[0].status, ToolCallStatus::Completed);
        assert!(matches!(cards[0].content.as_slice(), [ToolContent::Diff { .. }]));
        session.shutdown().await;
    })
    .await;
}

/// Test 2c: the elicitation fallback (no `elicitation.form` advertised) arrives as a card plus a permission request.
#[tokio::test]
async fn h4_2c_elicitation_falls_back_to_a_permission_request() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), "hermes-elicitation.json").await;
        let runner = session.clone();
        let turn = tokio::spawn(async move { runner.prompt("ask".to_owned()).await });
        let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        let id = permission_request_id(events.last().unwrap()).unwrap();
        session.answer_permission(&id, Some("dev".to_owned())).unwrap();
        assert_eq!(turn.await.unwrap().unwrap(), StopReason::EndTurn);
        events.extend(drain(&mut rx).await);
        let folded = transcript(&events);
        let Some(TranscriptItem::PermissionRequest(request)) =
            folded.items.iter().find(|i| matches!(i, TranscriptItem::PermissionRequest(_)))
        else {
            panic!("no permission request in {:?}", folded.items);
        };
        assert_eq!(request.title, "Which branch should I use?");
        assert_eq!(request.options.len(), 3);
        assert_eq!(tool_cards(&folded).len(), 1);
        session.shutdown().await;
    })
    .await;
}

/// Test 3: `session/load` replays user and agent items in order, with the notices, before any prompt.
#[tokio::test]
async fn h4_3_load_replays_the_conversation_with_notices() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let config = fake_agent_config(dir.path(), Some(&scenario("hermes-load.json")))
            .with_load_session("hermes-old-1");
        let (session, mut rx) = AcpSession::start(config).await.expect("load succeeds");
        assert_eq!(session.agent_session_id(), "hermes-old-1");
        assert!(session.capabilities().load_session);
        let folded = transcript(&drain(&mut rx).await);
        let shape: Vec<String> = folded
            .items
            .iter()
            .map(|item| match item {
                TranscriptItem::UserMessage { text, .. } => format!("user: {text}"),
                TranscriptItem::AgentMessage { text, .. } => format!("agent: {text}"),
                TranscriptItem::Notice { level, text } => format!("notice {level:?}: {text}"),
                other => format!("other: {other:?}"),
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                "user: earlier question",
                "agent: Earlier answer.",
                "notice Info: Earlier conversation summarized",
                "agent: Summary of the earlier conversation.",
                "user: a refused request",
                "notice Warning: The agent refused this content",
                "agent: The request was refused.",
            ]
        );
        // The session is usable afterwards.
        assert_eq!(session.prompt("replay".to_owned()).await.unwrap(), StopReason::EndTurn);
        session.shutdown().await;
    })
    .await;
}

/// Test 3b: asking an agent that cannot load sessions fails the start instead of starting a fresh session.
#[tokio::test]
async fn h4_3b_load_on_an_agent_without_the_capability_fails() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let config = fake_agent_config(dir.path(), None).with_load_session("x");
        let Err(error) = AcpSession::start(config).await else { panic!("must not start") };
        assert!(matches!(error, AcpError::Initialize(_)), "{error}");
    })
    .await;
}

/// Test 4: `session_info_update` becomes `TitleChanged`.
#[tokio::test]
async fn h4_4_session_info_update_becomes_a_title() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), "hermes-basic.json").await;
        session.prompt("go".to_owned()).await.unwrap();
        let events = drain(&mut rx).await;
        let titles: Vec<String> = updates(&events)
            .into_iter()
            .filter_map(|kind| match kind {
                SessionEventKind::TitleChanged(title) => Some(title),
                _ => None,
            })
            .collect();
        assert_eq!(titles, vec!["Basic run"]);
        session.shutdown().await;
    })
    .await;
}

/// Test 5: a side prompt during a running turn is answered while the turn continues and keeps the busy flag.
#[tokio::test]
async fn h4_5_side_prompt_runs_next_to_a_turn() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), "hermes-permission.json").await;
        let runner = session.clone();
        let turn = tokio::spawn(async move { runner.prompt("perm-check".to_owned()).await });
        let events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        let id = permission_request_id(events.last().unwrap()).unwrap();

        // The turn waits for the answer; a prompt is refused, a side prompt is not.
        assert!(matches!(session.prompt("again".to_owned()).await, Err(AcpError::Busy)));
        assert_eq!(session.side_prompt("/steer please".to_owned()).await.unwrap(), StopReason::EndTurn);
        assert!(!turn.is_finished(), "the turn continues");
        assert!(matches!(session.prompt("again".to_owned()).await, Err(AcpError::Busy)), "still busy");

        session.answer_permission(&id, Some("once".to_owned())).unwrap();
        assert_eq!(turn.await.unwrap().unwrap(), StopReason::EndTurn);
        // Without a turn a side prompt leaves the session idle: the next prompt is accepted.
        session.side_prompt("/steer later".to_owned()).await.unwrap();
        assert_eq!(session.prompt("plain".to_owned()).await.unwrap(), StopReason::EndTurn);
        session.shutdown().await;
    })
    .await;
}

/// Test 7: an agent that never answers `initialize` fails after the configured timeout (paused time).
#[tokio::test(start_paused = true)]
async fn h4_7_silent_agent_fails_initialize_after_the_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let command = AgentCommand {
        program: "sleep".to_owned(),
        args: vec!["3600".to_owned()],
        env: Vec::new(),
        env_remove_prefixes: Vec::new(),
    };
    let config = AcpSessionConfig::new(command, dir.path()).with_handshake_timeout(Duration::from_secs(30));
    let started = tokio::time::Instant::now();
    let Err(error) = AcpSession::start(config).await else { panic!("a silent agent must not start") };
    assert!(matches!(error, AcpError::Initialize(_)), "{error}");
    assert!(started.elapsed() >= Duration::from_secs(30), "failed too early: {:?}", started.elapsed());
    assert!(started.elapsed() < Duration::from_secs(90), "the default timeout was used");
}

/// The spawn path of Hermes: `<program> -p <profile> acp`, with the scenario named by the environment.
#[tokio::test]
async fn h4_hermes_spawn_path_passes_profile_and_acp_arguments() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        // A stand-in for the `hermes` executable that accepts exactly `-p work acp`.
        let wrapper = dir.path().join("hermes");
        let agent = env!("CARGO_BIN_EXE_dirigent-fake-agent");
        let script = scenario("hermes-basic.json");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\n[ \"$1 $2 $3\" = \"-p work acp\" ] || {{ echo \"bad arguments: $*\" >&2; exit 2; }}\nexec {agent} --script {}\n",
                script.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let command = AgentCommand {
            program: wrapper.display().to_string(),
            args: vec!["-p".to_owned(), "work".to_owned(), "acp".to_owned()],
            env: Vec::new(),
            env_remove_prefixes: vec!["HERMES_".to_owned()],
        };
        let (session, mut rx) = AcpSession::start(AcpSessionConfig::new(command, dir.path())).await.unwrap();
        session.prompt("go".to_owned()).await.unwrap();
        assert!(updates(&drain(&mut rx).await).contains(&SessionEventKind::TitleChanged("Basic run".to_owned())));
        session.shutdown().await;
    })
    .await;
}

/// Test 8: unknown updates and unknown `_meta` keys are ignored and the turn goes on.
#[tokio::test]
async fn h4_8_unknown_updates_and_meta_keys_are_ignored() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(
            dir.path(),
            "unknown.json",
            &json!({"chunk_delay_ms": 0, "prompts": [{"steps": [
                {"update": {"sessionUpdate": "agent_message_chunk", "messageId": "m", "content": {"type": "text", "text": "kept"},
                    "_meta": {"hermes": {"somethingNew": 7, "contentRefused": "not a bool"}, "other": {"x": 1}}}},
                {"update": {"sessionUpdate": "usage_update", "size": 10, "used": 1}},
                {"update": {"sessionUpdate": "current_mode_update", "currentModeId": "m1"}},
                {"update": {"sessionUpdate": "session_info_update", "title": null}},
                {"end": "end_turn"}
            ]}]}),
        );
        let (session, mut rx) = AcpSession::start(fake_agent_config(dir.path(), Some(&script))).await.unwrap();
        assert_eq!(session.prompt("go".to_owned()).await.unwrap(), StopReason::EndTurn);
        let folded = transcript(&drain(&mut rx).await);
        assert_eq!(agent_texts(&folded), vec!["kept"]);
        assert!(notices(&folded).is_empty(), "{:?}", folded.items);
        session.shutdown().await;
    })
    .await;
}

/// A lost turn: the error text with the `/discard` recovery becomes an error notice; the prompt still fails.
#[tokio::test]
async fn h4_lost_turn_error_becomes_a_notice() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), "hermes-lost-turn.json").await;
        assert!(session.prompt("lost".to_owned()).await.is_err());
        let folded = transcript(&drain(&mut rx).await);
        let found = notices(&folded);
        assert_eq!(found.len(), 1, "{:?}", folded.items);
        assert_eq!(found[0].0, NoticeLevel::Error);
        assert!(found[0].1.contains("/discard <admission_id>"), "{}", found[0].1);
        session.shutdown().await;
    })
    .await;
}
