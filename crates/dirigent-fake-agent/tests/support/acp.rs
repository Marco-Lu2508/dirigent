//! Helpers for the ACP client tests: fake agent configuration, scenario files and event collection.
#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dirigent_acp::{AcpEvent, AcpSessionConfig, AgentCommand};
use dirigent_types::{PermissionRequestId, SessionEventKind, TranscriptItem};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::timeout;

/// Upper bound for every acceptance test.
pub const TEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Runs a test body with the 10-second limit.
pub async fn within<F: Future>(future: F) -> F::Output {
    timeout(TEST_TIMEOUT, future).await.expect("test exceeded its 10 second limit")
}

/// Configuration that starts the merged fake agent binary in `cwd`, optionally with a scenario file.
pub fn fake_agent_config(cwd: &Path, script: Option<&Path>) -> AcpSessionConfig {
    let mut args = Vec::new();
    if let Some(script) = script {
        args.push("--script".to_owned());
        args.push(script.display().to_string());
    }
    AcpSessionConfig {
        command: AgentCommand {
            program: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
            args,
            env: Vec::new(),
            env_remove_prefixes: Vec::new(),
        },
        cwd: cwd.to_path_buf(),
    }
}

/// Path of a checked-in scenario in `crates/dirigent-fake-agent/scenarios/`.
pub fn scenario(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios").join(name)
}

/// Writes a scenario JSON document into `dir` and returns its path.
pub fn write_scenario(dir: &Path, name: &str, document: &Value) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec_pretty(document).expect("scenario serializes"))
        .expect("scenario file is written");
    path
}

/// Receives events until one satisfies `done`. Returns everything received, the matching event last.
pub async fn until(rx: &mut mpsc::Receiver<AcpEvent>, done: impl Fn(&AcpEvent) -> bool) -> Vec<AcpEvent> {
    let mut seen = Vec::new();
    loop {
        let event = rx.recv().await.expect("event stream ended before the expected event");
        let finished = done(&event);
        seen.push(event);
        if finished {
            return seen;
        }
    }
}

/// Receives events until the stream has been quiet for 300 ms.
pub async fn drain(rx: &mut mpsc::Receiver<AcpEvent>) -> Vec<AcpEvent> {
    let mut seen = Vec::new();
    while let Ok(Some(event)) = timeout(Duration::from_millis(300), rx.recv()).await {
        seen.push(event);
    }
    seen
}

/// The session updates among the events, in order.
pub fn updates(events: &[AcpEvent]) -> Vec<SessionEventKind> {
    events
        .iter()
        .filter_map(|event| match event {
            AcpEvent::Update(kind) => Some(kind.clone()),
            AcpEvent::Exited { .. } => None,
        })
        .collect()
}

/// The concatenated text of all agent message chunks.
pub fn message_text(events: &[AcpEvent]) -> String {
    updates(events)
        .into_iter()
        .filter_map(|kind| match kind {
            SessionEventKind::AgentMessageChunk { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

/// The id of a permission request if this event announces one.
pub fn permission_request_id(event: &AcpEvent) -> Option<PermissionRequestId> {
    match event {
        AcpEvent::Update(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request))) => {
            Some(request.id.clone())
        }
        _ => None,
    }
}
