//! Test 17: many sessions on one connection, and a stalled consumer that slows nobody else.

use std::time::{Duration, Instant};

use dirigent_types::{SessionEventKind, SessionState};
use futures::future::join_all;
use serde_json::{Value, json};

use crate::support::{Rig, Session, rig, scenario, turn};

/// Sessions started in the test, the stalled one included.
const SESSIONS: usize = 50;
/// Tool updates in the flood turn: more than a session's event buffer (1024) holds.
const FLOOD: usize = 1500;

fn flood_turn() -> Vec<Value> {
    let mut events = vec![
        json!({"type": "agent_start"}),
        json!({"type": "tool_execution_start", "toolCallId": "flood", "toolName": "bash", "args": {"command": "yes"}}),
    ];
    let update = json!({"type": "tool_execution_update", "toolCallId": "flood",
        "partialResult": {"content": [{"type": "text", "text": "y"}]}});
    events.extend(std::iter::repeat_n(update, FLOOD));
    events.push(json!({"type": "agent_end", "messages": []}));
    events
}

async fn idle(rig: &Rig) -> Session {
    let mut session = rig.start().await;
    session.until_state(&SessionState::Idle).await;
    session
}

/// One prompt and the time until its `TurnEnded`.
async fn timed_turn(mut session: Session) -> Duration {
    let started = Instant::now();
    session.prompt("ping").await.expect("prompt");
    session.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    started.elapsed()
}

/// 17. Fifty sessions share one connection and all finish their turn. One of them floods events that nobody
///     reads; the others' p95 turn latency stays under 200 ms.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_sessions_and_a_stalled_consumer() {
    let rig = rig(scenario(vec![turn("ok", 1000, 0), flood_turn()]));
    let mut stalled = idle(&rig).await;
    stalled.prompt("warm up").await.expect("prompt");
    stalled.until(|e| matches!(e, SessionEventKind::TurnEnded { .. })).await;
    stalled.until_state(&SessionState::Idle).await;
    let others: Vec<Session> = join_all((1..SESSIONS).map(|_| idle(&rig))).await;
    assert_eq!(others.len() + 1, SESSIONS);
    stalled.prompt("flood").await.expect("flood prompt");
    // Let the flood fill the stalled session's buffers before measuring.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut latencies: Vec<Duration> = join_all(others.into_iter().map(timed_turn)).await;
    latencies.sort();
    let p95 = latencies[(latencies.len() * 95).div_ceil(100) - 1];
    assert!(p95 < Duration::from_millis(200), "p95 {p95:?}, all {latencies:?}");
    assert_eq!(rig.received("create").len(), SESSIONS);
    drop(stalled);
    rig.finish();
}
