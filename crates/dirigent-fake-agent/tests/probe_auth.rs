//! CAT-7 tests: `AcpProbe` and `AcpAuth` against the fake agent.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use dirigent_acp::{AcpAuth, AcpError, AcpProbe, AcpSession, AgentCommand, ProbeOptions};
use serde_json::{Value, json};
use support::acp::{fake_agent_config, scenario, within, write_scenario};

fn command(script: &Path) -> AgentCommand {
    fake_agent_config(script.parent().unwrap(), Some(script)).command
}

fn opts(new_session: bool) -> ProbeOptions {
    ProbeOptions { timeout: Duration::from_secs(5), new_session }
}

/// The checked-in auth scenario with a state file in `dir`, so tests can observe and share the sign-in.
fn auth_script(dir: &Path) -> std::path::PathBuf {
    let mut doc: Value = serde_json::from_slice(&std::fs::read(scenario("p1_auth.json")).unwrap()).unwrap();
    doc["auth"]["state_file"] = json!(dir.join("state"));
    write_scenario(dir, "auth.json", &doc)
}

/// Number of live processes whose command line mentions `needle`.
fn processes_with(needle: &str) -> usize {
    let Ok(entries) = std::fs::read_dir("/proc") else { return 0 };
    entries
        .flatten()
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .filter(|cmd| String::from_utf8_lossy(cmd).contains(needle))
        .count()
}

/// Test 1 (and 9): both methods with the right flags, `can_logout`; the terminal one only appears when the client
/// advertises `auth.terminal`.
#[tokio::test]
async fn probe_reports_methods_and_logout() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = auth_script(dir.path());
        let report = AcpProbe::run(command(&script), dir.path().into(), opts(false)).await.expect("probe");
        let flags: Vec<_> = report.auth_methods.iter().map(|m| (m.id.as_str(), m.terminal)).collect();
        assert_eq!(flags, [("api-key", false), ("browser", true)]);
        assert!(report.can_logout);
        assert!(!report.auth_required, "no session/new was sent");
        assert_eq!(report.agent_name.as_deref(), Some("dirigent-fake-agent"));
        assert_eq!(report.agent_version.as_deref(), Some("0.1.0"));
    })
    .await;
}

/// Test 2: `session/new` refused with -32000 is a result, not an error.
#[tokio::test]
async fn required_auth_with_new_session_is_reported() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = auth_script(dir.path());
        let report = AcpProbe::run(command(&script), dir.path().into(), opts(true)).await.expect("probe");
        assert!(report.auth_required);
        assert_eq!(report.auth_methods.len(), 2);
    })
    .await;
}

/// Test 3: a session start against the same fake gives `AuthRequired` with the methods.
#[tokio::test]
async fn session_start_needs_auth() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = auth_script(dir.path());
        let result = AcpSession::start(fake_agent_config(dir.path(), Some(&script))).await;
        let Err(AcpError::AuthRequired(methods)) = result else { panic!("expected AuthRequired") };
        assert_eq!(methods.len(), 2);
    })
    .await;
}

/// Tests 4 and 5: authenticate, then sessions start; an unknown method is `Protocol`; after logout sessions are
/// refused again.
#[tokio::test]
async fn authenticate_then_start_then_logout() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = auth_script(dir.path());
        let (auth, report) = AcpAuth::connect(command(&script), dir.path().into()).await.expect("connect");
        assert!(report.auth_required);
        let unknown = auth.authenticate("nope").await;
        assert!(matches!(unknown, Err(AcpError::Protocol(_))), "got {unknown:?}");
        auth.authenticate("api-key").await.expect("authenticate");
        let (session, _rx) =
            AcpSession::start(fake_agent_config(dir.path(), Some(&script))).await.expect("starts");
        session.shutdown().await;
        auth.logout().await.expect("logout");
        let again = AcpSession::start(fake_agent_config(dir.path(), Some(&script))).await;
        assert!(matches!(again, Err(AcpError::AuthRequired(_))), "got {:?}", again.err());
        auth.close().await;
    })
    .await;
}

/// Test 6: a slow `initialize` ends the probe at the timeout and the process is gone.
#[tokio::test]
async fn timeout_kills_the_agent() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(dir.path(), "slow-init.json", &json!({"initialize_delay_ms": 8000}));
        let options = ProbeOptions { timeout: Duration::from_millis(500), new_session: false };
        let started = Instant::now();
        let result = AcpProbe::run(command(&script), dir.path().into(), options).await;
        assert!(started.elapsed() < Duration::from_millis(1500), "took {:?}", started.elapsed());
        assert!(matches!(result, Err(AcpError::Initialize(_))), "got {result:?}");
        assert_eq!(processes_with(&script.display().to_string()), 0, "agent still running");
    })
    .await;
}

/// Test 7: a crashing agent's stderr is part of the error.
#[tokio::test]
async fn crash_error_carries_stderr() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(dir.path(), "crash.json", &json!({"crash_on_start": true}));
        let Err(AcpError::Initialize(text)) =
            AcpProbe::run(command(&script), dir.path().into(), opts(true)).await
        else {
            panic!("expected Initialize");
        };
        assert!(text.contains("last stderr") && text.contains("crash_on_start"), "got {text}");
    })
    .await;
}

/// Test 8: twenty probes leave no process behind.
#[tokio::test]
async fn twenty_probes_leave_no_process() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = auth_script(dir.path());
        for _ in 0..20 {
            AcpProbe::run(command(&script), dir.path().into(), opts(true)).await.expect("probe");
        }
        assert_eq!(processes_with(&script.display().to_string()), 0, "agents left behind");
    })
    .await;
}
