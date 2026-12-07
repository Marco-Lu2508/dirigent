//! One server with the orchestration seams of the CO7 tests: a manual clock, a counting merge port and, when asked,
//! the fake spawner (otherwise the real one runs on the mock agents).
#![allow(dead_code)]

use std::sync::Arc;

use dirigent_drivers::AgentDriver;
use dirigent_drivers::ask::Clock;
use dirigent_sched::spawn::SessionSpawner;
use dirigent_sched::tasks::MergePort;
use dirigent_server::orch_state::OrchSeams;
use dirigent_types::{ProjectId, SessionId};
use serde_json::Value;

use super::orch_fake::{CountingMerge, FakeSpawner, ManualClock, add_project};
use super::{Client, TestOptions, TestServer};

/// A running server and everything a test needs to drive and inspect it.
pub struct Rig {
    pub server: TestServer,
    pub client: Client,
    pub spawner: FakeSpawner,
    pub merge: CountingMerge,
    pub clock: Arc<ManualClock>,
    pub project: ProjectId,
    pub dir: tempfile::TempDir,
}

impl Rig {
    /// Starts the server. `fake` replaces the session spawner with [`FakeSpawner`].
    pub async fn start(fake: bool) -> Self {
        Self::start_with(fake, false, None).await
    }

    /// Like [`Rig::start`]. `real_merge` keeps the production git merge of `approve` (the counting port is then not
    /// used); `agents` replaces the default mock agents.
    pub async fn start_with(fake: bool, real_merge: bool, agents: Option<Vec<Arc<dyn AgentDriver>>>) -> Self {
        let spawner = FakeSpawner::default();
        let merge = CountingMerge::default();
        let clock = Arc::new(ManualClock::default());
        let seams = OrchSeams {
            clock: Some(Arc::clone(&clock) as Arc<dyn Clock>),
            spawner: fake.then(|| Arc::new(spawner.clone()) as Arc<dyn SessionSpawner>),
            merge: (!real_merge).then(|| Arc::new(merge.clone()) as Arc<dyn MergePort>),
            engine: Some(true),
        };
        let server =
            TestServer::start_with(TestOptions { orch: seams, agents, ..TestOptions::default() }).await;
        spawner.bind(Arc::clone(&server.app.store));
        let client = Client::pair(&server).await;
        let dir = tempfile::tempdir().expect("tmp");
        let project = add_project(&server.app.store, dir.path());
        Self { server, client, spawner, merge, clock, project, dir }
    }

    /// POST with the CSRF header, a JSON content type (replacing the default) and extra headers.
    pub async fn post(&self, path: &str, body: &Value, extra: &[(&str, &str)]) -> (u16, Vec<u8>) {
        let mut headers = vec![("content-type", "application/json")];
        headers.extend_from_slice(extra);
        self.client.post_bytes(path, &headers, body.to_string().into_bytes()).await
    }

    /// POST and parse the answer as JSON (`Null` for an empty body).
    pub async fn post_json(&self, path: &str, body: &Value, extra: &[(&str, &str)]) -> (u16, Value) {
        let (status, bytes) = self.post(path, body, extra).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// The ids of every stored session.
    pub fn sessions(&self) -> Vec<SessionId> {
        let store = &self.server.app.store;
        store.list_sessions_by(false).expect("sessions").into_iter().map(|info| info.id).collect()
    }
}
