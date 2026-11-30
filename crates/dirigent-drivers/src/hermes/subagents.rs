//! Sub-agent tracking: polls `subagent.list` on the instance's control channel while a turn runs (or sub-agents are
//! still working), turns the rows into `SubagentsUpdated` events, and serves steer and interrupt.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use dirigent_hermes::HermesInstance;
use dirigent_hermes::gateway::{SubagentList, SubagentRow};
use dirigent_types::{SessionEventKind, SubagentAction, SubagentInfo, SubagentStatus};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::DriverError;

/// Time between two `subagent.list` calls.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Ends the polling task when the session's actor goes away.
pub(super) struct Poller(JoinHandle<()>);

impl Drop for Poller {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Starts the polling task of one session. `active` says whether a turn runs; rows arrive on the returned channel.
pub(super) fn spawn_poller(
    instance: Arc<HermesInstance>,
    session_id: String,
    active: watch::Receiver<bool>,
) -> (Poller, mpsc::Receiver<Vec<SubagentRow>>) {
    let (tx, rx) = mpsc::channel(4);
    let task = tokio::spawn(poll_loop(instance, session_id, active, tx));
    (Poller(task), rx)
}

async fn poll_loop(
    instance: Arc<HermesInstance>,
    session_id: String,
    mut active: watch::Receiver<bool>,
    out: mpsc::Sender<Vec<SubagentRow>>,
) {
    let mut watching = false;
    let mut warned = false;
    loop {
        if !watching && !*active.borrow() && active.changed().await.is_err() {
            return;
        }
        let turn_running = *active.borrow();
        let rows = list(&instance, &session_id).await;
        match rows {
            Ok(rows) => {
                warned = false;
                // Keep polling while a child works, even after the turn ended (background delegations), and once more
                // after the turn so that the last state is seen.
                watching = turn_running
                    || rows.iter().any(|row| status_of(row.status.as_deref()) == SubagentStatus::Running);
                if out.send(rows).await.is_err() {
                    return;
                }
            }
            Err(error) => {
                if !warned {
                    tracing::debug!(%error, "subagent.list failed; sub-agents are not updated until it works again");
                    warned = true;
                }
                watching = false;
            }
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

async fn list(instance: &HermesInstance, session_id: &str) -> Result<Vec<SubagentRow>, String> {
    let client = instance.rpc().await.map_err(|error| error.to_string())?;
    let list: SubagentList = client
        .call("subagent.list", json!({"session_id": session_id}))
        .await
        .map_err(|error| error.to_string())?;
    Ok(list.subagents)
}

/// Maps Hermes' status word.
fn status_of(status: Option<&str>) -> SubagentStatus {
    match status {
        Some("queued" | "running") => SubagentStatus::Running,
        Some("completed") => SubagentStatus::Done,
        Some("failed" | "error" | "timeout") => SubagentStatus::Error,
        Some("interrupted") => SubagentStatus::Cancelled,
        _ => SubagentStatus::Other,
    }
}

fn info_of(row: &SubagentRow) -> SubagentInfo {
    let name =
        row.goal.as_deref().map_or_else(|| row.subagent_id.clone(), |goal| goal.chars().take(60).collect());
    SubagentInfo {
        id: row.subagent_id.clone(),
        parent_id: row.parent_id.clone(),
        name,
        label: None,
        goal: row.goal.clone(),
        status: status_of(row.status.as_deref()),
        model: row.model.clone(),
        duration_ms: None,
        tool_count: row.tool_count.and_then(|count| u32::try_from(count).ok()),
        last_tool: row.last_tool.clone(),
        answer_preview: None,
        error: None,
        accepting_steer: row.accepting_steer.unwrap_or(false),
        handle: row.child_session_id.clone(),
    }
}

/// What the session knows about its sub-agents; turns each list into the changes since the previous one.
#[derive(Default)]
pub(super) struct Tracker {
    known: BTreeMap<String, SubagentInfo>,
}

impl Tracker {
    /// The `SubagentsUpdated` event for a new list, or `None` when nothing changed. A child that is no longer listed
    /// has finished; it stays in the tree as done.
    pub(super) fn update(&mut self, rows: &[SubagentRow]) -> Option<SessionEventKind> {
        let mut changed = Vec::new();
        let mut listed = Vec::new();
        for row in rows {
            let info = info_of(row);
            listed.push(info.id.clone());
            if self.known.get(&info.id) != Some(&info) {
                self.known.insert(info.id.clone(), info.clone());
                changed.push(info);
            }
        }
        for (id, info) in &mut self.known {
            if !listed.contains(id) && !info.status.is_finished() {
                info.status = SubagentStatus::Done;
                info.accepting_steer = false;
                changed.push(info.clone());
            }
        }
        (!changed.is_empty()).then_some(SessionEventKind::SubagentsUpdated {
            changed,
            removed: Vec::new(),
            resync: false,
        })
    }
}

/// Steers or interrupts a sub-agent through the gateway.
pub(super) async fn act(
    instance: Arc<HermesInstance>,
    session_id: String,
    subagent_id: String,
    action: SubagentAction,
) -> Result<(), DriverError> {
    let client = instance.rpc().await.map_err(|error| DriverError::Protocol(error.to_string()))?;
    let (method, params, expected) = match action {
        SubagentAction::Steer { text } => (
            "subagent.steer",
            json!({"session_id": session_id, "subagent_id": subagent_id, "text": text}),
            "status",
        ),
        SubagentAction::Cancel => {
            ("subagent.interrupt", json!({"session_id": session_id, "subagent_id": subagent_id}), "found")
        }
        SubagentAction::Delete => return Err(DriverError::Unsupported("deleting sub-agents".to_owned())),
    };
    let result: Value =
        client.call(method, params).await.map_err(|error| DriverError::Rejected(error.to_string()))?;
    let accepted = match expected {
        "status" => result.get("status").and_then(Value::as_str) == Some("queued"),
        _ => result.get("found").and_then(Value::as_bool) == Some(true),
    };
    if accepted {
        Ok(())
    } else {
        Err(DriverError::Rejected(format!("the sub-agent `{subagent_id}` did not take the request")))
    }
}
