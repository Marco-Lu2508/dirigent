//! CV-05 / CAT-7 handshake tests: terminal auth is advertised, `session/new` auth errors carry the methods.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_acp::{AcpError, AcpSession};
use serde_json::json;
use support::acp::{fake_agent_config, scenario, within, write_scenario};

/// Test 1: against a required-auth fake, start answers `AuthRequired` with both methods and their flags. The
/// terminal method only appears when the client advertised `auth.terminal`.
#[tokio::test]
async fn auth_required_start_reports_methods_with_terminal_flags() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let config = fake_agent_config(dir.path(), Some(&scenario("p1_auth.json")));
        let Err(AcpError::AuthRequired(methods)) = AcpSession::start(config).await else {
            panic!("expected AuthRequired");
        };
        let flags: Vec<_> = methods.iter().map(|m| (m.id.as_str(), m.terminal)).collect();
        assert_eq!(flags, [("api-key", false), ("browser", true)]);
        assert_eq!(methods[0].name, "API key");
    })
    .await;
}

/// Test 2: once the agent is signed in (state file exists), start succeeds.
#[tokio::test]
async fn start_succeeds_when_already_authenticated() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(scenario("p1_auth.json")).unwrap()).unwrap();
        let state = dir.path().join("state");
        std::fs::write(&state, "authenticated\n").unwrap();
        doc["auth"]["state_file"] = json!(state);
        let script = write_scenario(dir.path(), "auth.json", &doc);
        let (session, _rx) =
            AcpSession::start(fake_agent_config(dir.path(), Some(&script))).await.expect("starts");
        session.shutdown().await;
    })
    .await;
}

/// Test 3: other `session/new` errors keep their mapping (`Initialize`), not `AuthRequired`.
#[tokio::test]
async fn other_errors_are_not_auth_required() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(dir.path(), "crash.json", &json!({"crash_on_start": true}));
        let config = fake_agent_config(dir.path(), Some(&script));
        let result = AcpSession::start(config).await;
        assert!(matches!(result, Err(AcpError::Initialize(_))), "got {:?}", result.err());
    })
    .await;
}
