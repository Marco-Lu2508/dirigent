//! P5 PFM1 acceptance test 1 and the refusal order of the supervisor: the gate decides before anything is spawned.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::Path;
use std::sync::Arc;

use dirigent_desktop::{DesktopError, Gate, Supervisor, SupervisorConfig, is_sandboxed};
use dirigent_types::DesktopSettings;

/// The decision with an environment value and a `/.dockerenv` answer.
fn decide(env: Option<&str>, exists: bool) -> bool {
    let env = env.map(str::to_owned);
    is_sandboxed(&move |_name: &str| env.clone(), &move |_path: &Path| exists)
}

/// Test 1: true only for `DIRIGENT_SANDBOX=1` together with the marker file.
#[test]
fn sandboxed_only_with_the_variable_and_the_marker_file() {
    assert!(decide(Some("1"), true));
    assert!(!decide(None, true), "variable missing");
    assert!(!decide(Some("0"), true), "variable 0");
    assert!(!decide(Some("true"), true), "only the exact value 1 counts");
    assert!(!decide(Some("1"), false), "marker file missing");
}

/// The lookup asks for the right name and the right file.
#[test]
fn the_gate_asks_for_the_variable_and_for_dockerenv() {
    let asked_env = |name: &str| (name == "DIRIGENT_SANDBOX").then(|| "1".to_owned());
    let asked_file = |path: &Path| path == Path::new("/.dockerenv");
    assert!(is_sandboxed(&asked_env, &asked_file));
}

/// A supervisor whose program does not exist and whose directories are under a temporary path.
fn supervisor(gate: Gate, root: &Path) -> Supervisor {
    let config = SupervisorConfig {
        xvfb_program: root.join("no-such-xvfb").to_string_lossy().into_owned(),
        lock_dir: root.join("lock"),
        socket_dir: root.join("sock"),
    };
    let factory: dirigent_desktop::SourceFactory = Arc::new(|_| Err(DesktopError::Capture));
    Supervisor::new(gate, config, factory, Arc::new(|_event| {}))
}

/// Start refuses with `NotSandboxed` first (also when the setting is off) and with `Disabled` second; neither
/// touches the file system.
#[tokio::test]
async fn start_refuses_before_it_touches_anything() {
    let dir = tempfile::tempdir().unwrap();
    let outside = supervisor(Gate::new(Arc::new(|_| None), Arc::new(|_| true)), dir.path());
    let on = DesktopSettings { enabled: true, ..DesktopSettings::default() };
    assert_eq!(outside.start(&on, 320, 240).await.unwrap_err(), DesktopError::NotSandboxed);
    assert_eq!(
        outside.start(&DesktopSettings::default(), 320, 240).await.unwrap_err(),
        DesktopError::NotSandboxed
    );
    let inside = supervisor(Gate::new(Arc::new(|_| Some("1".to_owned())), Arc::new(|_| true)), dir.path());
    assert_eq!(
        inside.start(&DesktopSettings::default(), 320, 240).await.unwrap_err(),
        DesktopError::Disabled
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing was created");
    assert!(!inside.status().await.running);
}

/// An unusable size is refused after the gate and before any directory is made.
#[tokio::test]
async fn start_refuses_an_unusable_size() {
    let dir = tempfile::tempdir().unwrap();
    let inside = supervisor(Gate::new(Arc::new(|_| Some("1".to_owned())), Arc::new(|_| true)), dir.path());
    let on = DesktopSettings { enabled: true, ..DesktopSettings::default() };
    assert_eq!(inside.start(&on, 10, 240).await.unwrap_err(), DesktopError::BadSize);
    assert_eq!(inside.start(&on, 320, 99_999).await.unwrap_err(), DesktopError::BadSize);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// Error texts carry no path and no command line.
#[test]
fn error_messages_are_fixed_sentences() {
    for err in
        [DesktopError::NotSandboxed, DesktopError::Disabled, DesktopError::Spawn, DesktopError::SocketDir]
    {
        let text = err.to_string();
        assert!(!text.contains('/') && !text.contains("Xvfb"), "{text}");
        assert_ne!(err.code(), "");
    }
}
