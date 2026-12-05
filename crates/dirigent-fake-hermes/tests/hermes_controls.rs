//! Session controls of the Hermes driver (`session/set_config_option`, which Hermes 0.23.3 answers for its `model`,
//! `reasoning_effort` and `edit_approval_policy` options), and the working directory of a remote instance, against
//! the fake Hermes and the fake agent.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod driver_support;

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_drivers::hermes::{
    HermesDriver, HermesInstance, HermesInstanceConfig, ProfileFilter, SshTarget, Transport,
};
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, StartSession};
use dirigent_types::{ControlValue, SessionEventKind, SessionState};
use driver_support::{Fixture, is_state, scenario, until};
use tokio::sync::oneshot;

/// The pickers are reported before `Idle`, and a pick reaches the agent and comes back as `ControlsChanged`.
#[tokio::test]
async fn controls_are_reported_before_idle_and_can_be_set() {
    let fx = Fixture::new(&[], false);
    let mut handle = fx.start(None, &scenario("p1_controls.json")).await.unwrap();
    let started = until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    let model = started
        .iter()
        .find_map(|e| match e {
            SessionEventKind::ControlsChanged(controls) => controls.get("model").cloned(),
            _ => None,
        })
        .expect("the model control arrives before Idle");
    assert_eq!(model.value, ControlValue::Select("deep-0".to_owned()));

    let (reply, answer) = oneshot::channel();
    let pick = SessionCommand::SetControl {
        control_id: "model".to_owned(),
        value: ControlValue::Select("deep-1".to_owned()),
        reply,
    };
    handle.commands.send(pick).await.unwrap();
    answer.await.unwrap().expect("the agent accepted the model");
    let changed = until(&mut handle, |e| matches!(e, SessionEventKind::ControlsChanged(_))).await;
    let reported = changed.iter().rev().find_map(|e| match e {
        SessionEventKind::ControlsChanged(c) => c.get("model").map(|o| o.value.clone()),
        _ => None,
    });
    assert_eq!(reported, Some(ControlValue::Select("deep-1".to_owned())));

    // A value the agent did not offer is refused before anything is sent.
    let (reply, answer) = oneshot::channel();
    let wrong = SessionCommand::SetControl {
        control_id: "model".to_owned(),
        value: ControlValue::Select("nope".to_owned()),
        reply,
    };
    handle.commands.send(wrong).await.unwrap();
    assert!(matches!(answer.await.unwrap(), Err(DriverError::Rejected(_))));
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

fn remote_driver(transport: Transport) -> HermesDriver {
    let cfg = HermesInstanceConfig {
        id: "remote".to_owned(),
        program: "hermes".to_owned(),
        home: None,
        profiles: ProfileFilter::All,
        transport,
        warm_spare: false,
    };
    HermesDriver::new(Arc::new(HermesInstance::new(cfg)), true)
}

/// The working directory is checked on this machine only when Hermes runs here. A remote one exists over there:
/// the start gets as far as the (failing) connection instead of refusing the path locally.
#[tokio::test]
async fn a_remote_working_directory_is_not_checked_on_this_machine() {
    let dir = tempfile::tempdir().unwrap();
    let missing = PathBuf::from("/home/dirigent/cwd-that-only-exists-on-the-remote-side");
    assert!(!missing.exists());
    let known_hosts = dir.path().join("known_hosts");
    std::fs::write(&known_hosts, "").unwrap();
    let ssh = Transport::Ssh(SshTarget {
        destination: "ssh://dirigent@127.0.0.1:1".to_owned(),
        program: "hermes".to_owned(),
        known_hosts,
        control_dir: dir.path().to_path_buf(),
    });
    let remote = remote_driver(ssh).start_session(StartSession::new(&missing)).await.unwrap_err();
    assert!(!remote.to_string().contains("working directory does not exist"), "{remote}");

    let docker = Transport::Docker { container: "no-such-container-for-this-test".to_owned() };
    let remote = remote_driver(docker).start_session(StartSession::new(&missing)).await.unwrap_err();
    assert!(!remote.to_string().contains("working directory does not exist"), "{remote}");

    let local = remote_driver(Transport::Local).start_session(StartSession::new(&missing)).await.unwrap_err();
    assert!(local.to_string().contains("working directory does not exist"), "{local}");
}
