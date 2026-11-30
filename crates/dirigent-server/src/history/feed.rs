//! Feeds the sessions Dirigent drives into the history: after each finished turn and when a session closes.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use dirigent_history::{SessionKey, SessionMeta, SourceLocation, SourceStamp};
use dirigent_types::{SessionEventKind, SessionId, SessionInfo, Transcript, TranscriptItem};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::hooks::{HookCtx, SessionHook};

/// The shortest time between two feeds of one session.
const MIN_INTERVAL: Duration = Duration::from_secs(2);

/// The history hook: remembers when each session was last fed.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(Feed::default())
}

#[derive(Default)]
struct Feed {
    last: Arc<Mutex<Window>>,
}

#[derive(Default)]
struct Window {
    fed_at: HashMap<SessionId, Instant>,
    /// Sessions with a delayed feed already scheduled.
    waiting: HashSet<SessionId>,
}

impl SessionHook for Feed {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let closed = batch.iter().any(|kind| matches!(kind, SessionEventKind::Closed));
            if ctx.turn_end.is_none() && !closed {
                return;
            }
            if !ctx.state.history.enabled() {
                return;
            }
            match self.claim(id, closed, Instant::now()) {
                Claim::Now => feed(ctx.state, id).await,
                Claim::Later(wait) => self.later(ctx.state.clone(), id.clone(), wait),
                Claim::Covered => {}
            }
        })
    }
}

/// What to do about a turn end or a close.
enum Claim {
    /// Feed now.
    Now,
    /// Feed after this long; nothing is scheduled yet.
    Later(Duration),
    /// A delayed feed is already scheduled and will read the newest transcript.
    Covered,
}

impl Feed {
    /// Decides what a turn end or close at `now` does; `now` is a parameter so that tests control the clock.
    fn claim(&self, id: &SessionId, closed: bool, now: Instant) -> Claim {
        let mut window = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if closed {
            window.fed_at.remove(id);
            window.waiting.remove(id);
            return Claim::Now;
        }
        let left = window
            .fed_at
            .get(id)
            .map(|at| MIN_INTERVAL.saturating_sub(now.saturating_duration_since(*at)))
            .filter(|left| !left.is_zero());
        match left {
            None => {
                window.fed_at.insert(id.clone(), now);
                Claim::Now
            }
            Some(_) if window.waiting.contains(id) => Claim::Covered,
            Some(left) => {
                window.waiting.insert(id.clone());
                Claim::Later(left)
            }
        }
    }

    fn later(&self, state: AppState, id: SessionId, wait: Duration) {
        let window = Arc::clone(&self.last);
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            {
                let mut window = window.lock().unwrap_or_else(PoisonError::into_inner);
                window.waiting.remove(&id);
                window.fed_at.insert(id.clone(), Instant::now());
            }
            feed(&state, &id).await;
        });
    }
}

/// Reads the session from the store and hands it to the history service.
async fn feed(state: &AppState, id: &SessionId) {
    let store = Arc::clone(&state.store);
    let handle = Arc::clone(&state.history);
    let id = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let Some(service) = handle.service() else { return Ok(()) };
        let Some(info) = store.get_session(&id)? else { return Ok(()) };
        let transcript = store.load_transcript(&id)?;
        if let Some(meta) = meta_of(&info, &transcript) {
            service.upsert_dirigent(meta, transcript, id.to_string());
        }
        Ok::<(), dirigent_store::StoreError>(())
    })
    .await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::warn!(error = %err, "could not record a session in the history"),
        Err(err) => tracing::warn!(error = %err, "history feed task failed"),
    }
}

/// The history record of a Dirigent session. `None` while it has no message yet: such a session is not history.
fn meta_of(info: &SessionInfo, transcript: &Transcript) -> Option<SessionMeta> {
    let messages = transcript
        .items
        .iter()
        .filter(|item| {
            matches!(item, TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. })
        })
        .count();
    if messages == 0 {
        return None;
    }
    // Without the agent's own id, the Dirigent id keeps the key unique.
    let native = info.agent_session_id.clone().unwrap_or_else(|| info.id.to_string());
    let stamp = SourceStamp { len: transcript.items.len() as u64, modified_ms: info.updated_at_ms };
    Some(SessionMeta {
        key: SessionKey::new(info.agent_id.clone(), native),
        title: Some(info.title.clone()).filter(|title| !title.is_empty()),
        cwd: Some(info.cwd.clone()).filter(|cwd| !cwd.is_empty()),
        git_branch: None,
        models: Vec::new(),
        created_at_ms: info.created_at_ms,
        updated_at_ms: info.updated_at_ms,
        message_count: u32::try_from(messages).unwrap_or(u32::MAX),
        usage: dirigent_types::TokenUsage::default(),
        parent: None,
        location: SourceLocation::file(PathBuf::new()),
        stamp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> SessionId {
        SessionId::new(text)
    }

    #[test]
    fn a_burst_inside_the_window_is_one_feed_now_and_one_later() {
        let feed = Feed::default();
        let (a, t0) = (id("a"), Instant::now());
        assert!(matches!(feed.claim(&a, false, t0), Claim::Now));
        let Claim::Later(wait) = feed.claim(&a, false, t0 + Duration::from_millis(500)) else {
            panic!("the second turn end must wait")
        };
        assert_eq!(wait, Duration::from_millis(1500));
        for ms in [600, 900, 1200, 1900] {
            let claim = feed.claim(&a, false, t0 + Duration::from_millis(ms));
            assert!(matches!(claim, Claim::Covered), "the delayed feed covers the burst");
        }
        // Another session has its own window.
        assert!(matches!(feed.claim(&id("b"), false, t0 + Duration::from_millis(700)), Claim::Now));
    }

    #[test]
    fn a_turn_end_after_the_window_feeds_again_and_a_close_always_does() {
        let feed = Feed::default();
        let (a, t0) = (id("a"), Instant::now());
        assert!(matches!(feed.claim(&a, false, t0), Claim::Now));
        let later = t0 + MIN_INTERVAL + Duration::from_millis(1);
        assert!(matches!(feed.claim(&a, false, later), Claim::Now));
        assert!(matches!(feed.claim(&a, false, later + Duration::from_millis(1)), Claim::Later(_)));
        assert!(matches!(feed.claim(&a, true, later + Duration::from_millis(2)), Claim::Now));
    }
}
