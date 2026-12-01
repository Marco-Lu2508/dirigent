//! Real-binary suite: runs the Prime driver against a real `prime-agent` daemon started by the PR-T1 harness.
//!
//! Needs `--features test-seams` (the scripted-engine seam `create.config.script`) and `DIRIGENT_PRIME_BIN` naming the
//! binary. Both are required, so without them the suite compiles to nothing and the ignored tests skip with a notice.
//! Nightly run: `DIRIGENT_PRIME_BIN=<path> cargo test -p dirigent-drivers --features test-seams --test prime_real -- --ignored`.
//! Nothing here calls a model: every turn comes from a scripted faux response.
#![cfg(feature = "test-seams")]
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

// The harness lives in the dirigent-prime test tree; it is shared, not copied.
#[path = "../../dirigent-prime/tests/support/mod.rs"]
mod support;

use std::time::Duration;

use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_drivers::{AgentDriver, SessionCommand, StartSession};
use dirigent_prime::{Endpoint, SpawnPolicy};
use dirigent_types::{AgentId, AgentInfo, AgentProtocol, SessionEventKind};
use serde_json::json;
use tokio::sync::oneshot;

use support::real_prime::RealPrime;

/// How long a test waits for one event.
const WAIT: Duration = Duration::from_secs(20);

/// The scripted turns S1 uses: a first answer with one tool call, then a second answer.
fn script_turns() -> serde_json::Value {
    json!({ "responses": [
        { "text": "first answer", "toolCalls": [
            { "toolCallId": "call-1", "toolName": "bash", "args": { "command": "ls" }, "result": "a.txt", "delayMs": 200 }
        ] },
        "second answer"
    ] })
}

/// A driver whose daemon is the real one: it connects to the harness socket and never spawns a daemon.
fn driver_for(prime: &RealPrime, script: &std::path::Path) -> PrimeDriver {
    let info = AgentInfo {
        id: AgentId::new("prime"),
        name: "Prime Agent".to_owned(),
        protocol: AgentProtocol::Prime,
        available: true,
        description: None,
        runtime: None,
    };
    let mut endpoint = Endpoint::new(prime.socket.clone(), prime.binary.clone());
    endpoint.spawn = SpawnPolicy::Never;
    endpoint.agent_dir = Some(prime.agent_dir.clone());
    let mut config = PrimeAgentConfig::new(info, endpoint);
    config.test_script = Some(script.to_path_buf());
    PrimeDriver::new(config)
}

/// Starts a real daemon, or prints a skip notice and returns `None` when `DIRIGENT_PRIME_BIN` is unset.
async fn setup(name: &str) -> Option<(RealPrime, PrimeDriver)> {
    let Some(prime) = RealPrime::start().await else {
        support::skip("DIRIGENT_PRIME_BIN is not set");
        return None;
    };
    let script = prime.script(name, &script_turns());
    let driver = driver_for(&prime, &script);
    Some((prime, driver))
}

/// S1 through the driver: a fresh session, one prompt with a tool call, and a clean turn end.
#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; runs the real daemon"]
async fn s1_basics_through_the_driver() {
    let Some((prime, driver)) = setup("s1-driver").await else { return };
    let mut session = tokio::time::timeout(WAIT, driver.start_session(StartSession::new(prime.work.clone())))
        .await
        .expect("start within 20 s")
        .expect("start session");

    let (accepted, answer) = oneshot::channel();
    session
        .commands
        .send(SessionCommand::Prompt { text: "hello".to_owned(), accepted })
        .await
        .expect("session alive");
    tokio::time::timeout(WAIT, answer)
        .await
        .expect("prompt answered")
        .expect("reply")
        .expect("prompt accepted");

    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(WAIT, session.events.recv())
            .await
            .expect("event within 20 s")
            .expect("events open");
        let ended = matches!(event, SessionEventKind::TurnEnded { .. });
        seen.push(event);
        if ended {
            break;
        }
    }
    let texts: Vec<String> = seen
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::AgentMessageChunk { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.concat().contains("first answer"), "agent text missing: {texts:?}");
    assert!(
        seen.iter()
            .any(|e| matches!(e, SessionEventKind::ItemAdded(dirigent_types::TranscriptItem::ToolCall(_)))),
        "tool call missing: {seen:?}"
    );
}
