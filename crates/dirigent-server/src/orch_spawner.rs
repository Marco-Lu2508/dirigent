//! [`ServerSpawner`]: the server's [`SessionSpawner`] over the real session manager, prompt path and event hub (CO7).
//!
//! Order of `spawn`, each step before the next: (1) refuse while the halt is engaged, (2) take the hub feed, so no
//! event of the child can be missed, (3) create the session through [`SessionManager::create_with`] (the same path a
//! user session takes), (4) record `parent_session_id` and `origin` through `Store::set_session_origin`, (5) wait
//! until the driver is up, (6) check the halt again, (7) hand the prompt to [`send_prompt`] (the queue's send path).
//! A step that fails closes the session again. The sandbox choice is passed to the directory as `Some(required)`:
//! a catalog agent honours it; a configured driver ignores it, as for every session of the server.
//!
//! `subscribe` returns the feed taken in step (2), filtered to the child. When the channel is full, chunk-like events
//! are dropped and lifecycle events wait, as the trait documents. When the hub drops events for a slow feed, the
//! feed answers with the stored state of the child, so a terminal state is never lost.
//!
//! Ask policy and budget gate server-side, not here: `NewSession` has no ask/budget field and the drivers expose
//! no control for either (their controls are model/reasoning/mode/speed), so `spec.ask`/`spec.budget` are not
//! forwarded into the session. `dirigent-sched` enforces them around the session instead: a delegation's
//! `FailClosed` questions are answered declined by its forwarder and its runtime/cost/turn limits stop the child
//! through `stop` here; a task run's watcher charges turns and reported cost and stops the session over budget.
//!
//! The child's `Created` event is published before its origin is set (step 4), so a browser may show the session as a
//! user session for a moment; its list entry corrects itself on the next list.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

use dirigent_protocol::api::ErrorCode;
use dirigent_sched::delegation::HaltCheck;
use dirigent_sched::spawn::{
    CHILD_EVENT_CAPACITY, SandboxFailure, SessionSpawner, SessionSpec, SpawnError, StopReason,
};
use dirigent_types::{
    Origin, QuestionId, QuestionResolution, SandboxPolicy, SessionEventKind, SessionId, SessionState,
};
use futures::future::BoxFuture;
use tokio::sync::{broadcast, mpsc};

use crate::app::{AppParts, AppState};
use crate::error::HttpError;
use crate::hub::{Envelope, Stamped};
use crate::prompt::{PromptCall, PromptOrigin, send_prompt};
use crate::sessions::{NewSession, blocking};

/// How often `stop` retries a session that is still starting, and how long it waits between tries.
const STOP_TRIES: u32 = 50;
const STOP_WAIT: Duration = Duration::from_millis(100);

type Feeds = Arc<Mutex<HashMap<SessionId, mpsc::Receiver<SessionEventKind>>>>;

/// The production spawner. Create it with [`ServerSpawner::new`], wire it with [`ServerSpawner::attach`] once the
/// state exists; until then every call is refused.
#[derive(Default)]
pub struct ServerSpawner {
    state: OnceLock<Weak<AppParts>>,
    halt: OnceLock<Weak<dyn HaltCheck>>,
    feeds: Feeds,
}

impl ServerSpawner {
    /// An unwired spawner.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Gives the spawner the state it creates sessions in and the halt it asks. The first call wins.
    pub fn attach(&self, state: Weak<AppParts>, halt: Weak<dyn HaltCheck>) {
        let _ = self.state.set(state);
        let _ = self.halt.set(halt);
    }

    fn state(&self) -> Result<AppState, SpawnError> {
        let parts = self.state.get().and_then(Weak::upgrade);
        parts
            .map(AppState::from_parts)
            .ok_or_else(|| SpawnError::Failed("the server is not running".to_owned()))
    }

    /// Refuses while the halt is engaged, and when no halt is wired (fail closed).
    fn refuse_when_halted(&self) -> Result<(), SpawnError> {
        match self.halt.get().and_then(Weak::upgrade) {
            Some(halt) if !halt.is_engaged() => Ok(()),
            Some(_) => Err(SpawnError::Failed("orchestration is halted".to_owned())),
            None => Err(SpawnError::Failed("the halt is not wired".to_owned())),
        }
    }

    async fn spawn_session(&self, spec: SessionSpec) -> Result<SessionId, SpawnError> {
        self.refuse_when_halted()?;
        let state = self.state()?;
        let feed = state.hub.subscribe(None).live;
        let cwd = match spec.cwd.clone() {
            Some(cwd) => Some(cwd),
            None => inherited_cwd(&state, &spec.parent).await,
        };
        let request = NewSession {
            agent_id: spec.target.agent.clone(),
            cwd,
            project_id: None,
            profile: spec.target.profile.clone(),
            resume: None,
            sandbox: Some(spec.sandbox == SandboxPolicy::Required),
        };
        let info = state.sessions.create_with(request).await.map_err(map_http)?;
        let id = info.id;
        let rx = pump(&state, id.clone(), feed, Arc::clone(&self.feeds));
        if let Err(error) = self.start_turn(&state, &spec, &id).await {
            let _ = state.sessions.close(&id).await;
            return Err(error);
        }
        self.feeds.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), rx);
        Ok(id)
    }

    async fn start_turn(
        &self,
        state: &AppState,
        spec: &SessionSpec,
        id: &SessionId,
    ) -> Result<(), SpawnError> {
        let (parent, origin) = match &spec.origin {
            Origin::User => (None, "user"),
            Origin::Agent { session, .. } => (Some(session.clone()), "agent"),
            Origin::Task { .. } => (None, "task"),
        };
        let (store, target) = (Arc::clone(&state.store), id.clone());
        blocking(move || store.set_session_origin(&target, parent.as_ref(), origin))
            .await
            .map_err(map_http)?;
        crate::resume::wait_until_idle(state, id).await.map_err(map_http)?;
        // The last look at the halt before the prompt reaches the agent.
        self.refuse_when_halted()?;
        let call =
            PromptCall { text: spec.prompt.clone(), attachments: Vec::new(), origin: PromptOrigin::Queue };
        send_prompt(state, id, call).await.map_err(map_http)
    }

    async fn stop_session(&self, id: SessionId) -> Result<(), SpawnError> {
        let state = self.state()?;
        let (store, target) = (Arc::clone(&state.store), id.clone());
        let info = blocking(move || store.get_session(&target)).await.map_err(map_http)?;
        match info.map(|info| info.state) {
            None | Some(SessionState::Closed | SessionState::Failed { .. }) => return Ok(()),
            Some(_) => {}
        }
        for _ in 0..STOP_TRIES {
            match state.sessions.close(&id).await {
                Ok(()) => return Ok(()),
                Err(error) if error.0.code == ErrorCode::NotFound => return Ok(()),
                // Still starting: the command channel is not there yet.
                Err(error) if error.0.code == ErrorCode::Conflict => tokio::time::sleep(STOP_WAIT).await,
                Err(error) => return Err(map_http(error)),
            }
        }
        Err(SpawnError::Failed("the session did not leave its start in time".to_owned()))
    }
}

impl SessionSpawner for ServerSpawner {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        Box::pin(self.spawn_session(spec))
    }

    fn stop(&self, id: SessionId, _reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(self.stop_session(id))
    }

    fn subscribe(
        &self,
        id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        Box::pin(async move {
            self.feeds.lock().unwrap_or_else(PoisonError::into_inner).remove(&id).ok_or(SpawnError::NotFound)
        })
    }

    fn answer(
        &self,
        id: SessionId,
        request: QuestionId,
        resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            let state = self.state()?;
            let command = |reply| dirigent_drivers::SessionCommand::AnswerQuestion {
                request_id: request,
                answer: resolution,
                reply,
            };
            crate::passthrough::dispatch(&state, &id, command).await.map_err(map_http)
        })
    }
}

/// The working directory of the parent session, for a child that names none.
async fn inherited_cwd(state: &AppState, parent: &SessionId) -> Option<String> {
    let (store, id) = (Arc::clone(&state.store), parent.clone());
    blocking(move || store.get_session(&id)).await.ok().flatten().map(|info| info.cwd)
}

fn map_http(error: HttpError) -> SpawnError {
    match error.0.code {
        ErrorCode::NotFound => SpawnError::NotFound,
        ErrorCode::AgentUnavailable if error.0.message.contains("sandbox") => {
            SpawnError::Sandbox(SandboxFailure::Unavailable)
        }
        _ => SpawnError::Failed(error.0.message),
    }
}

/// Events a full feed may drop: chunks and updates that a later event supersedes.
fn droppable(kind: &SessionEventKind) -> bool {
    matches!(
        kind,
        SessionEventKind::AgentMessageChunk { .. }
            | SessionEventKind::ThoughtChunk { .. }
            | SessionEventKind::ToolCallUpdated(_)
            | SessionEventKind::PlanUpdated { .. }
            | SessionEventKind::UsageUpdated(_)
            | SessionEventKind::SubagentsUpdated { .. }
    )
}

/// Filters the hub feed to one session into a bounded channel. Ends when the child is closed or deleted, when the
/// receiver is dropped or when the hub is gone, and then forgets the unclaimed receiver.
fn pump(
    state: &AppState,
    id: SessionId,
    mut feed: broadcast::Receiver<Stamped>,
    feeds: Feeds,
) -> mpsc::Receiver<SessionEventKind> {
    let (tx, rx) = mpsc::channel(CHILD_EVENT_CAPACITY);
    let store = Arc::clone(&state.store);
    tokio::spawn(async move {
        loop {
            let item = tokio::select! {
                () = tx.closed() => break,
                item = feed.recv() => item,
            };
            let kind = match item {
                Ok((_, Envelope::Session(event))) if event.session_id == id => event.kind,
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(_)) => match stored_state(&store, &id) {
                    Some(kind) => kind,
                    None => continue,
                },
                Err(broadcast::error::RecvError::Closed) => break,
            };
            let last = matches!(kind, SessionEventKind::Closed | SessionEventKind::Deleted);
            if droppable(&kind) {
                if let Err(mpsc::error::TrySendError::Closed(_)) = tx.try_send(kind) {
                    break;
                }
            } else if tx.send(kind).await.is_err() {
                break;
            }
            if last {
                break;
            }
        }
        feeds.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    });
    rx
}

/// After a lag: the stored state of the session as one event.
fn stored_state(store: &dirigent_store::Store, id: &SessionId) -> Option<SessionEventKind> {
    store.get_session(id).ok().flatten().map(|info| SessionEventKind::StateChanged(info.state))
}
