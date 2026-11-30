//! Transcript load: a stored session of about 10 MiB of events, timed from request to the complete response body.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, bail};
use dirigent_protocol::routes;
use dirigent_store::Store;
use dirigent_types::{AgentId, MessageId, SessionEventKind, SessionId, SessionInfo, SessionState};
use serde_json::json;

use crate::harness::{Client, start};

/// Size of the stored event log the measurement loads.
pub const TARGET_BYTES: usize = 10 * 1024 * 1024;

/// Text carried by each seeded chunk. Chunks are the bulk of a real transcript.
const CHUNK_TEXT_BYTES: usize = 1024;

/// Seeds one session with events totalling at least [`TARGET_BYTES`] of JSON, and returns its id and the event count.
///
/// # Errors
///
/// Fails if the store cannot be written or an event cannot be serialised.
pub fn seed(store: &Store, target_bytes: usize) -> anyhow::Result<(SessionId, usize)> {
    let id = SessionId::new(uuid::Uuid::now_v7().to_string());
    let now = now_ms();
    let info = SessionInfo {
        id: id.clone(),
        agent_id: AgentId::new("bench"),
        title: "Bench transcript".to_owned(),
        cwd: ".".to_owned(),
        state: SessionState::Idle,
        created_at_ms: now,
        updated_at_ms: now,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    };
    store.insert_session(&info).context("cannot insert the bench session")?;

    let message = MessageId::new(uuid::Uuid::now_v7().to_string());
    let text = "x".repeat(CHUNK_TEXT_BYTES);
    let mut batch = Vec::with_capacity(512);
    let mut written = 0usize;
    let mut count = 0usize;
    while written < target_bytes {
        let event = SessionEventKind::AgentMessageChunk { id: message.clone(), text: text.clone() };
        written += serde_json::to_string(&event).context("cannot serialise a seeded event")?.len();
        batch.push(event);
        count += 1;
        if batch.len() == 512 {
            store.append_events(&id, &batch).context("cannot append seeded events")?;
            batch.clear();
        }
    }
    store.append_events(&id, &batch).context("cannot append seeded events")?;
    Ok((id, count))
}

/// Current time in milliseconds since the Unix epoch; zero if the clock is before 1970.
fn now_ms() -> i64 {
    let millis =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    i64::try_from(millis).unwrap_or(i64::MAX)
}

/// Seeds the transcript session in `data_dir`, starts the server on it, and returns one timing per measured run.
///
/// The first `warmup` requests are discarded; the rest are timed from sending the request to the last body byte.
///
/// # Errors
///
/// Fails if the store or server cannot be set up, the transcript request fails, or the body is not complete JSON.
pub async fn measure(
    data_dir: &Path,
    target_bytes: usize,
    warmup: usize,
    runs: usize,
) -> anyhow::Result<Vec<f64>> {
    let store = Store::open(&data_dir.join("dirigent.sqlite3")).context("cannot open the bench store")?;
    let (id, _) = seed(&store, target_bytes)?;
    drop(store);

    let running = start(data_dir, Vec::new()).await?;
    let client = Client::pair(running.addr).await?;
    let body = json!({ "session_id": id });

    let mut samples = Vec::with_capacity(runs);
    for index in 0..warmup + runs {
        let started = Instant::now();
        let resp = client.post(routes::GET_TRANSCRIPT, &body).await?;
        if resp.status() != reqwest::StatusCode::OK {
            bail!("transcript answered {}", resp.status());
        }
        let bytes = resp.bytes().await.context("transcript body could not be read")?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let parsed: serde_json::Value =
            serde_json::from_slice(&bytes).context("transcript body is not complete JSON")?;
        if parsed.get("items").is_none() {
            bail!("transcript body has no items");
        }
        if index >= warmup {
            samples.push(elapsed_ms);
        }
    }
    Ok(samples)
}
