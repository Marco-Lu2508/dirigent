//! Test helper for the git routes: a running server with one fixture repository registered as a project.
//! Included by `p2_git_skeleton.rs` through `mod git_support;`, which also declares `mod support;`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::time::Duration;

use dirigent_git::testkit::FixtureRepo;
use dirigent_types::{GitEvent, GlobalEvent, ProjectId};
use serde_json::{Value, json};

use super::support::ws::Events;
use super::support::{Client, TestOptions, TestServer};

/// A running server with its client and the registered fixture.
pub struct GitTestServer {
    pub server: TestServer,
    pub client: Client,
    pub fixture: FixtureRepo,
    pub project: ProjectId,
}

impl GitTestServer {
    /// Starts a server, pairs a client and registers a fresh fixture repository as a project.
    pub async fn start() -> Self {
        Self::start_with_fixture(FixtureRepo::new()).await
    }

    /// Starts a server with the given fixture registered as a project. The fixture's folder is the only project root,
    /// so sessions and project references inside it resolve and folders outside it do not.
    pub async fn start_with_fixture(fixture: FixtureRepo) -> Self {
        let root = std::fs::canonicalize(fixture.root()).expect("canonical fixture").display().to_string();
        let options = TestOptions {
            settings: Some(json!({ "general": { "project_roots": [root] } })),
            ..TestOptions::default()
        };
        Self::start_with_options(options, fixture).await
    }

    /// Starts a server with the given options and fixture; the fixture is registered as a project.
    pub async fn start_with_options(options: TestOptions, fixture: FixtureRepo) -> Self {
        let server = TestServer::start_with(options).await;
        let client = Client::pair(&server).await;
        let path = fixture.root().display().to_string();
        let (status, body) =
            client.post_json(dirigent_protocol::routes::PROJECT_ADD, &json!({ "path": path })).await;
        assert_eq!(status, 200, "adding the fixture as a project: {body}");
        let project = ProjectId::new(body["id"].as_str().expect("project id"));
        Self { server, client, fixture, project }
    }

    /// POSTs a JSON body to a git route; returns the status and parsed body.
    pub async fn post(&self, route: &str, body: &Value) -> (u16, Value) {
        self.client.post_json(route, body).await
    }

    /// Opens an event stream and sends `resume` at the current sequence, so live events arrive at once. Call it
    /// before the action under test: events published earlier are not replayed.
    pub async fn events(&self) -> Events {
        let mut events = Events::open(&self.server, None).await;
        let since = events.server_seq;
        events.send(&json!({ "type": "resume", "since": since })).await;
        events
    }
}

/// Collects the `GlobalEvent::Git` frames that arrive on `events` within `wait`, in arrival order.
pub async fn collect_git(events: &mut Events, wait: Duration) -> Vec<GitEvent> {
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + wait;
    while let Ok(frame) = tokio::time::timeout_at(deadline, events.next()).await {
        if frame["type"] == "global"
            && let Ok(GlobalEvent::Git(event)) = serde_json::from_value::<GlobalEvent>(frame["event"].clone())
        {
            out.push(event);
        }
    }
    out
}

/// The revision carried by a `Changed` event.
#[must_use]
pub fn revision_of(event: &GitEvent) -> u64 {
    match event {
        GitEvent::Changed { revision, .. } => *revision,
    }
}
