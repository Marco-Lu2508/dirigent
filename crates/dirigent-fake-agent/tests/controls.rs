//! CAT-8 acceptance tests: session controls end to end against the fake agent (snapshots, set commands, routing).
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use dirigent_acp::{AcpError, AcpSession, AgentCommand};
use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentId, AgentInfo, AgentProtocol, ControlKind, ControlSource, ControlValue, SessionControls,
    SessionEventKind, SessionState,
};
use serde_json::{Value, json};
use support::acp::{drain, fake_agent_config, message_text, scenario, within, write_scenario};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// The checked-in scenario with a request log added, so that a test can see which `session/set_*` requests arrived.
fn logged(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let mut doc: Value = serde_json::from_slice(&std::fs::read(scenario(name)).unwrap()).unwrap();
    let log = dir.join("requests.log");
    doc["controls"]["request_log"] = json!(log);
    (write_scenario(dir, name, &doc), log)
}

fn requests(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log).map_or_else(|_| Vec::new(), |text| text.lines().map(str::to_owned).collect())
}

async fn start(
    script: &Path,
    dir: &Path,
) -> (AcpSession, tokio::sync::mpsc::Receiver<dirigent_acp::AcpEvent>) {
    AcpSession::start(fake_agent_config(dir, Some(script))).await.expect("session starts")
}

async fn reply(session: &AcpSession, rx: &mut tokio::sync::mpsc::Receiver<dirigent_acp::AcpEvent>) -> String {
    session.prompt("go".to_owned()).await.unwrap();
    message_text(&drain(rx).await)
}

fn select(value: &str) -> ControlValue {
    ControlValue::Select(value.to_owned())
}

fn driver(script: &Path) -> AcpDriver {
    AcpDriver::new(AcpAgentConfig {
        info: AgentInfo {
            id: AgentId::new("fake"),
            name: "Fake agent".to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        },
        command: AgentCommand {
            program: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
            args: vec!["--script".to_owned(), script.display().to_string()],
            env: Vec::new(),
            env_remove_prefixes: Vec::new(),
        },
    })
}

/// Events until the stream has been quiet for 300 ms.
async fn quiet(handle: &mut SessionHandle) -> Vec<SessionEventKind> {
    let mut seen = Vec::new();
    while let Ok(Some(event)) = timeout(Duration::from_millis(300), handle.events.recv()).await {
        seen.push(event);
    }
    seen
}

fn snapshots(events: &[SessionEventKind]) -> Vec<&SessionControls> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::ControlsChanged(c) => Some(c),
            _ => None,
        })
        .collect()
}

async fn set_through_driver(
    handle: &SessionHandle,
    id: &str,
    value: ControlValue,
) -> Result<(), DriverError> {
    let (reply, answer) = oneshot::channel();
    let command = SessionCommand::SetControl { control_id: id.to_owned(), value, reply };
    handle.commands.send(command).await.expect("command is accepted");
    answer.await.expect("driver answers")
}

/// Test 4: `ControlsChanged` arrives after the handshake, before `Idle`, with the expected options.
#[tokio::test]
async fn t4_snapshot_arrives_before_idle() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle =
            driver(&scenario("p1_controls.json")).start_session(StartSession::new(dir.path())).await.unwrap();
        let events = quiet(&mut handle).await;
        let at =
            |pred: &dyn Fn(&SessionEventKind) -> bool| events.iter().position(pred).expect("event present");
        let changed = at(&|e| matches!(e, SessionEventKind::ControlsChanged(_)));
        let idle = at(&|e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle)));
        assert!(changed < idle, "{events:?}");
        let controls = snapshots(&events)[0];
        let shape: Vec<_> = controls.options.iter().map(|o| (o.id.as_str(), o.kind, o.source)).collect();
        assert_eq!(
            shape,
            [
                ("model", ControlKind::Model, ControlSource::ConfigOption),
                ("effort", ControlKind::Reasoning, ControlSource::ConfigOption),
                ("stream", ControlKind::Other, ControlSource::ConfigOption),
                ("mode", ControlKind::Mode, ControlSource::Mode),
            ]
        );
        let model = controls.get("model").unwrap();
        assert_eq!(model.value, select("deep-0"));
        let groups: Vec<_> = model.choices.iter().map(|c| c.group.as_deref()).collect();
        assert_eq!(groups, [Some("fast"), Some("slow")]);
        assert_eq!(controls.get("stream").unwrap().value, ControlValue::Toggle(true));
        assert_eq!(controls.get("mode").unwrap().value, select("ask"));
    })
    .await;
}

/// Test 5: a config option change updates the snapshot and the agent's next reply.
#[tokio::test]
async fn t5_set_model_updates_snapshot_and_reply() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(&scenario("p1_controls.json"), dir.path()).await;
        assert!(reply(&session, &mut rx).await.contains("[model=deep-0"));
        session.set_control("model", select("deep-1")).await.unwrap();
        assert_eq!(session.controls().unwrap().get("model").unwrap().value, select("deep-1"));
        session.set_control("stream", ControlValue::Toggle(false)).await.unwrap();
        assert_eq!(session.controls().unwrap().get("stream").unwrap().value, ControlValue::Toggle(false));
        assert!(reply(&session, &mut rx).await.contains("[model=deep-1"));
        session.shutdown().await;
    })
    .await;
}

/// Test 6: an unknown id, a value outside the choices or the wrong kind of value is rejected and nothing is sent.
#[tokio::test]
async fn t6_invalid_changes_are_rejected_unsent() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (script, log) = logged(dir.path(), "p1_controls.json");
        let (session, _rx) = start(&script, dir.path()).await;
        for (id, value) in [
            ("nope", select("a")),
            ("model", select("deep-9")),
            ("model", ControlValue::Toggle(true)),
            ("stream", select("on")),
            ("mode", select("sudo")),
        ] {
            let error = session.set_control(id, value).await.unwrap_err();
            assert!(matches!(error, AcpError::Rejected(_)), "{id}: {error:?}");
        }
        assert!(requests(&log).is_empty(), "{:?}", requests(&log));
        assert_eq!(session.controls().unwrap().get("model").unwrap().value, select("deep-0"));
        session.set_control("model", select("deep-1")).await.unwrap();
        assert_eq!(requests(&log), ["session/set_config_option"]);
        session.shutdown().await;
    })
    .await;
}

/// Test 7: a mode goes through `session/set_mode`, a legacy model through `session/set_model`.
#[tokio::test]
async fn t7_routing_by_source() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (script, log) = logged(dir.path(), "p1_legacy.json");
        let (session, mut rx) = start(&script, dir.path()).await;
        let shape: Vec<_> =
            session.controls().unwrap().options.iter().map(|o| (o.id.clone(), o.source)).collect();
        assert_eq!(
            shape,
            [("mode".to_owned(), ControlSource::Mode), ("model".to_owned(), ControlSource::LegacyModel)]
        );
        session.set_control("mode", select("code")).await.unwrap();
        session.set_control("model", select("m2")).await.unwrap();
        assert_eq!(requests(&log), ["session/set_mode", "session/set_model"]);
        let controls = session.controls().unwrap();
        assert_eq!(
            (controls.get("mode").unwrap().value.clone(), controls.get("model").unwrap().value.clone()),
            (select("code"), select("m2"))
        );
        let text = reply(&session, &mut rx).await;
        assert!(text.contains("[model=m2 mode=code"), "{text}");
        session.shutdown().await;
    })
    .await;
}

/// Test 8: an agent that resends its options every turn yields one snapshot for N turns, and one more per change.
#[tokio::test]
async fn t8_resend_every_turn_is_deduped() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle =
            driver(&scenario("p1_controls.json")).start_session(StartSession::new(dir.path())).await.unwrap();
        assert_eq!(snapshots(&quiet(&mut handle).await).len(), 1);
        for _ in 0..3 {
            let (accepted, answer) = oneshot::channel();
            handle.commands.send(SessionCommand::Prompt { text: "go".to_owned(), accepted }).await.unwrap();
            answer.await.unwrap().unwrap();
            let events = quiet(&mut handle).await;
            assert!(snapshots(&events).is_empty(), "{events:?}");
        }
        set_through_driver(&handle, "effort", select("high")).await.unwrap();
        let events = quiet(&mut handle).await;
        let seen = snapshots(&events);
        assert_eq!(seen.len(), 1, "{events:?}");
        assert_eq!(seen[0].get("effort").unwrap().value, select("high"));
        let rejected = set_through_driver(&handle, "effort", select("max")).await;
        assert!(matches!(rejected, Err(DriverError::Rejected(_))), "{rejected:?}");
        let after = quiet(&mut handle).await;
        assert_eq!(snapshots(&after).len(), 0, "{after:?}");
    })
    .await;
}

/// Test 10: `set_model` is advertised exactly when a settable Model control exists.
#[tokio::test]
async fn t10_set_model_capability_follows_the_model_control() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let modes_only = write_scenario(
            dir.path(),
            "modes.json",
            &json!({"controls": {"modes": {"current": "a", "available": ["a", "b"]}}, "prompts": []}),
        );
        for (script, expected) in [
            (scenario("p1_controls.json"), true),
            (scenario("p1_legacy.json"), true),
            (modes_only, false),
            (scenario("streaming.json"), false),
        ] {
            let (session, _rx) = start(&script, dir.path()).await;
            assert_eq!(session.capabilities().set_model, expected, "{script:?}");
            assert_eq!(
                session.controls().is_some(),
                script.ends_with("p1_controls.json")
                    || script.ends_with("p1_legacy.json")
                    || script.ends_with("modes.json")
            );
            session.shutdown().await;
        }
    })
    .await;
}
