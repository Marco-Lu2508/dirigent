//! The world of the CO13 chains: the real server (through [`Rig`]) with scripted agents, the production git merge, a
//! git repository made with the testkit (`GIT_CONFIG_GLOBAL=/dev/null` in every git call it makes) registered as a
//! project, and the temporary data directory that is `DIRIGENT_HOME`.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::api::TranscriptResponse;
use dirigent_protocol::routes;
use dirigent_types::{
    DelegationId, GlobalEvent, OrchEvent, ProjectId, SessionId, SessionState, TaskId, TaskState,
    TranscriptItem,
};
use serde_json::{Value, json};

use super::orch_agent::ScriptedDriver;
use super::orch_fake::add_project;
use super::orch_rig::Rig;

/// The header with which a request says it acts for an agent session.
pub const AGENT: &str = "x-dirigent-agent-session";

/// The server, the scripted agents and the repository of one test.
pub struct World {
    pub rig: Rig,
    pub repo: FixtureRepo,
    pub project: ProjectId,
    /// Runs tasks (the first agent: the server picks the first available one).
    pub coder: ScriptedDriver,
    /// The agent of parent sessions.
    pub parent: ScriptedDriver,
    /// The agent of delegated children.
    pub child: ScriptedDriver,
}

/// Polls `check` every 20 ms until it holds; fails after `secs` seconds (a deadline, not a wait).
pub async fn wait_until(what: &str, secs: u64, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

impl World {
    /// Starts the server with the production merge and a repository with one commit on `main`.
    pub async fn start() -> Self {
        let (coder, parent, child) =
            (ScriptedDriver::new("coder"), ScriptedDriver::new("parent"), ScriptedDriver::new("child"));
        let agents = vec![coder.arc(), parent.arc(), child.arc()];
        let rig = Rig::start_with(false, true, Some(agents)).await;
        let repo = FixtureRepo::new();
        repo.write_bytes("README.md", b"# fixture\n");
        let _ = repo.git(&["add", "README.md"]);
        let _ = repo.git(&["commit", "-q", "-m", "initial"]);
        let root = std::fs::canonicalize(repo.root()).expect("canonical repo");
        let project = add_project(&rig.server.app.store, &root);
        let world = Self { rig, repo, project, coder, parent, child };
        // The production merge needs an identity; the runner of the server reads no user configuration.
        let patch = json!({ "patch": { "git": { "author": { "name": "Dirigent", "email": "dirigent@example.invalid" } } } });
        let (status, body) = world.rig.client.post_json(routes::SETTINGS_UPDATE, &patch).await;
        assert_eq!(status, 200, "{body}");
        world
    }

    /// `git status --porcelain` of the main repository.
    pub fn main_status(&self) -> String {
        self.repo.git(&["status", "--porcelain"])
    }

    /// `DIRIGENT_HOME/tasks`.
    pub fn tasks_dir(&self) -> PathBuf {
        std::fs::canonicalize(&self.rig.server.data_dir).expect("home").join("tasks")
    }

    /// The state of a session as stored.
    pub fn session_state(&self, id: &SessionId) -> Option<SessionState> {
        self.rig.server.app.store.get_session(id).expect("read").map(|info| info.state)
    }

    /// Creates a session of `agent` through the API and waits until it is idle.
    pub async fn create_session(&self, agent: &str) -> SessionId {
        let (status, info) =
            self.rig.client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": agent })).await;
        assert_eq!(status, 200, "{info}");
        let id = SessionId::new(info["id"].as_str().expect("id"));
        wait_until("the session to be idle", 10, || self.session_state(&id) == Some(SessionState::Idle))
            .await;
        id
    }

    /// The transcript of a session, through the API.
    pub async fn transcript(&self, id: &SessionId) -> TranscriptResponse {
        let (status, body) =
            self.rig.client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_value(body).expect("transcript")
    }

    /// The delegation summary items of a session's transcript: `(kind, text)` of every `delegation_summary` note.
    pub async fn summaries(&self, id: &SessionId) -> Vec<String> {
        let items = self.transcript(id).await.items;
        items
            .into_iter()
            .filter_map(|item| match item {
                TranscriptItem::AgentNote { kind, text } if kind == "delegation_summary" => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Waits until the parent transcript holds `count` delegation summaries and returns them.
    pub async fn wait_summaries(&self, parent: &SessionId, count: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let found = self.summaries(parent).await;
            if found.len() >= count {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {count} delegation summaries, got {found:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A parent session of `agent` delegates `prompt` to the `child` agent, acting as itself. Returns the delegation.
    pub async fn delegate(&self, parent: &SessionId, prompt: &str) -> DelegationId {
        let body = json!({ "parent": parent, "target": { "agent": "child" }, "prompt": prompt });
        let (status, id) =
            self.rig.post_json(routes::DELEGATION_START, &body, &[(AGENT, parent.as_str())]).await;
        assert_eq!(status, 200, "{id}");
        DelegationId::new(id.as_str().expect("delegation id"))
    }

    /// The child session of a delegation.
    pub fn child_of(&self, id: &DelegationId) -> SessionId {
        let row = self.rig.server.app.store.orch().delegation_row(id).expect("read").expect("row");
        row.child.expect("child session")
    }

    /// Creates a task for the project (title, prompt) through the API.
    pub async fn create_task(&self, title: &str, prompt: &str) -> TaskId {
        let draft =
            json!({ "project": self.project, "title": title, "prompt": prompt, "base_branch": "main" });
        let (status, id) = self.rig.post_json(routes::TASK_CREATE, &draft, &[]).await;
        assert_eq!(status, 200, "{id}");
        TaskId::new(id.as_str().expect("task id"))
    }

    /// Runs a task through the API; returns the status and the body.
    pub async fn run_task(&self, task: &TaskId) -> (u16, Value) {
        self.rig.post_json(&routes::TASK_RUN.replace("{id}", task.as_str()), &json!({}), &[]).await
    }

    /// The stored state of a task.
    pub fn task_state(&self, task: &TaskId) -> TaskState {
        self.rig.server.app.store.orch().task_row(task).expect("read").expect("task").state
    }

    /// The session of the latest run of a task.
    pub fn task_session(&self, task: &TaskId) -> SessionId {
        let run = self.rig.server.app.store.orch().latest_task_run(task).expect("read").expect("run");
        run.session.expect("run session")
    }

    /// The audit actions about a task or its runs, oldest first.
    pub fn audit_of(&self, task: &TaskId) -> Vec<String> {
        let runs = self.rig.server.app.store.orch().task_runs_of(task).expect("runs");
        let mut subjects: Vec<String> = runs.iter().map(|run| run.id.as_str().to_owned()).collect();
        subjects.push(task.as_str().to_owned());
        let conn =
            rusqlite::Connection::open(self.rig.server.app.config.database_path()).expect("raw connection");
        let mut stmt =
            conn.prepare("SELECT action, subject_id FROM orch_audit ORDER BY seq").expect("prepare");
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)));
        rows.expect("query")
            .map(|row| row.expect("row"))
            .filter(|(_, s)| subjects.contains(s))
            .map(|r| r.0)
            .collect()
    }

    /// The `TaskState` events the hub published for `task` since sequence `since`, oldest first.
    pub fn task_events(&self, task: &TaskId, since: u64) -> Vec<TaskState> {
        let events = self.rig.server.hub.replay_since(since).expect("replay");
        let mut states = Vec::new();
        for (_, envelope) in events {
            let dirigent_server::hub::Envelope::Global(GlobalEvent::Orch(OrchEvent::TaskState {
                task: id,
                state,
            })) = envelope
            else {
                continue;
            };
            if id == *task {
                states.push(state);
            }
        }
        states
    }
}
