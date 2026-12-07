//! In-process fake of the session spawner for the delegation tests. It records every call, creates the child session
//! row in the store as the server would, and lets a test push events into the child's bounded event channel.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dirigent_sched::spawn::{CHILD_EVENT_CAPACITY, SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_store::Store;
use dirigent_types::{
    Origin, QuestionId, QuestionResolution, SessionEventKind, SessionId, SessionInfo, SessionState,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

#[derive(Default)]
struct State {
    spawns: Vec<SessionSpec>,
    stops: Vec<(SessionId, StopReason)>,
    answers: Vec<(SessionId, QuestionId)>,
    fail_spawn: Option<SpawnError>,
    senders: HashMap<SessionId, mpsc::Sender<SessionEventKind>>,
    receivers: HashMap<SessionId, mpsc::Receiver<SessionEventKind>>,
    next: u32,
}

/// The fake. Clones share one state.
#[derive(Clone)]
pub struct FakeSpawner {
    store: Arc<Store>,
    state: Arc<Mutex<State>>,
}

impl FakeSpawner {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store, state: Arc::new(Mutex::new(State::default())) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("fake spawner lock")
    }

    /// The next `spawn` fails with this error.
    pub fn fail_next_spawn(&self, error: SpawnError) {
        self.lock().fail_spawn = Some(error);
    }

    pub fn spawns(&self) -> Vec<SessionSpec> {
        self.lock().spawns.clone()
    }

    pub fn stops(&self) -> Vec<(SessionId, StopReason)> {
        self.lock().stops.clone()
    }

    pub fn answers(&self) -> Vec<(SessionId, QuestionId)> {
        self.lock().answers.clone()
    }

    /// The child sessions created so far, oldest first.
    pub fn children(&self) -> Vec<SessionId> {
        let state = self.lock();
        (1..=state.next).map(|n| SessionId::new(format!("child-{n}"))).collect()
    }

    /// Pushes one event into the child's channel.
    pub async fn emit(&self, child: &SessionId, kind: SessionEventKind) {
        let tx = self.lock().senders.get(child).cloned().expect("known child");
        tx.send(kind).await.expect("the forwarder still listens");
    }

    /// Pushes one event and ignores a closed channel (the forwarder may have ended on its own).
    pub async fn emit_lossy(&self, child: &SessionId, kind: SessionEventKind) {
        let tx = self.lock().senders.get(child).cloned();
        if let Some(tx) = tx {
            let _ = tx.send(kind).await;
        }
    }

    /// Closes the child's event channel, as a spawner does when the child session is gone.
    pub fn close_events(&self, child: &SessionId) {
        self.lock().senders.remove(child);
    }
}

impl SessionSpawner for FakeSpawner {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        Box::pin(async move {
            let (id, rx) = {
                let mut state = self.lock();
                state.spawns.push(spec.clone());
                if let Some(error) = state.fail_spawn.take() {
                    return Err(error);
                }
                state.next += 1;
                let id = SessionId::new(format!("child-{}", state.next));
                let (tx, rx) = mpsc::channel(CHILD_EVENT_CAPACITY);
                state.senders.insert(id.clone(), tx);
                (id, rx)
            };
            let info = SessionInfo {
                id: id.clone(),
                agent_id: spec.target.agent.clone(),
                title: "child".to_owned(),
                cwd: "/tmp/work".to_owned(),
                state: SessionState::Starting,
                created_at_ms: 1,
                updated_at_ms: 1,
                project_id: None,
                archived_at_ms: None,
                forked_from: None,
                activity: None,
                agent_session_id: None,
                profile: spec.target.profile.clone(),
            };
            self.store.insert_session(&info).map_err(|e| SpawnError::Failed(e.to_string()))?;
            let origin = match spec.origin {
                Origin::Agent { .. } => "agent",
                _ => "task",
            };
            self.store
                .set_session_origin(&id, Some(&spec.parent), origin)
                .map_err(|e| SpawnError::Failed(e.to_string()))?;
            self.lock().receivers.insert(id.clone(), rx);
            Ok(id)
        })
    }

    fn stop(&self, id: SessionId, reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            self.lock().stops.push((id, reason));
            Ok(())
        })
    }

    fn subscribe(
        &self,
        id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        Box::pin(async move { self.lock().receivers.remove(&id).ok_or(SpawnError::NotFound) })
    }

    fn answer(
        &self,
        id: SessionId,
        request: QuestionId,
        _resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            self.lock().answers.push((id, request));
            Ok(())
        })
    }
}
