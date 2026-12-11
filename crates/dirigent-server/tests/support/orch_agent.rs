//! The scripted fake agent of the CO13 chains. It is an `AgentDriver` like the mock one, plus what a task needs:
//! it writes a file into its working directory and commits it, it can ask a question and wait for the answer, and
//! it can hold a turn open until the session is closed. Prompt words (matched as whole words):
//! - `ask`: asks the text question `q1` and waits for `AnswerQuestion`; the value the agent receives is recorded;
//! - `slow`: holds the turn until `Cancel` or `Close`;
//! - `write <name>`: writes `<name>` into the working directory and commits it on the checked-out branch.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use dirigent_drivers::ask::resolve::agent_result;
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, MessageId, QuestionId, QuestionKind,
    QuestionRequest, SessionEventKind, SessionState, StopReason, TranscriptItem,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

type Events = mpsc::Sender<SessionEventKind>;
type Commands = mpsc::Receiver<SessionCommand>;

/// The scripted agent. Clones share what the agent received and the directories it started in.
#[derive(Clone)]
pub struct ScriptedDriver {
    info: AgentInfo,
    received: Arc<Mutex<Vec<String>>>,
    cwds: Arc<Mutex<Vec<PathBuf>>>,
}

impl ScriptedDriver {
    /// An available agent with the given id.
    #[must_use]
    pub fn new(id: &str) -> Self {
        let info = AgentInfo {
            id: AgentId::new(id),
            name: format!("Scripted {id}"),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        };
        Self { info, received: Arc::default(), cwds: Arc::default() }
    }

    /// The driver as the trait object the server takes.
    #[must_use]
    pub fn arc(&self) -> Arc<dyn AgentDriver> {
        Arc::new(self.clone())
    }

    /// What the agent got back for each question it asked (the literal text the agent reads).
    #[must_use]
    pub fn received(&self) -> Vec<String> {
        self.received.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The working directory of every session started.
    #[must_use]
    pub fn cwds(&self) -> Vec<PathBuf> {
        self.cwds.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl AgentDriver for ScriptedDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        self.cwds.lock().unwrap_or_else(PoisonError::into_inner).push(params.cwd.clone());
        let (received, cwd) = (Arc::clone(&self.received), params.cwd);
        Box::pin(async move {
            let (commands, cmd_rx) = mpsc::channel(32);
            let (evt_tx, events) = mpsc::channel(256);
            tokio::spawn(actor(cmd_rx, evt_tx, cwd, received));
            let capabilities = AgentCapabilities { cancel: true, ..AgentCapabilities::default() };
            Ok(SessionHandle { capabilities, agent_session_id: None, commands, events })
        })
    }
}

async fn send(events: &Events, kind: SessionEventKind) {
    let _ = events.send(kind).await;
}

async fn close(events: &Events) {
    send(events, SessionEventKind::StateChanged(SessionState::Closed)).await;
    send(events, SessionEventKind::Closed).await;
}

async fn actor(mut cmds: Commands, events: Events, cwd: PathBuf, received: Arc<Mutex<Vec<String>>>) {
    send(&events, SessionEventKind::StateChanged(SessionState::Starting)).await;
    send(&events, SessionEventKind::StateChanged(SessionState::Idle)).await;
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            SessionCommand::Prompt { text, accepted } => {
                let _ = accepted.send(Ok(()));
                if !turn(&text, &mut cmds, &events, &cwd, &received).await {
                    return;
                }
            }
            SessionCommand::Close => return close(&events).await,
            other => {
                let what = other.name();
                other.refuse(DriverError::Unsupported(what.to_owned()));
            }
        }
    }
}

/// One turn; `false` when the session was closed during it.
async fn turn(
    text: &str,
    cmds: &mut Commands,
    events: &Events,
    cwd: &Path,
    received: &Mutex<Vec<String>>,
) -> bool {
    let id = || MessageId::new(uuid::Uuid::now_v7().to_string());
    let user = TranscriptItem::UserMessage { id: id(), text: text.to_owned(), attachments: Vec::new() };
    send(events, SessionEventKind::ItemAdded(user)).await;
    send(events, SessionEventKind::StateChanged(SessionState::Running)).await;
    let mut stop = StopReason::EndTurn;
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.contains(&"ask") {
        let request = QuestionRequest {
            id: QuestionId::new("q1"),
            message: "Which file?".to_owned(),
            kind: QuestionKind::Text,
            resolution: None,
        };
        send(events, SessionEventKind::ItemAdded(TranscriptItem::Question(request))).await;
        send(events, SessionEventKind::StateChanged(SessionState::AwaitingInput)).await;
        loop {
            match cmds.recv().await {
                Some(SessionCommand::AnswerQuestion { request_id, answer, reply }) => {
                    let _ = reply.send(Ok(()));
                    received.lock().unwrap_or_else(PoisonError::into_inner).push(agent_result(&answer));
                    send(events, SessionEventKind::QuestionResolved { id: request_id, resolution: answer })
                        .await;
                    send(events, SessionEventKind::StateChanged(SessionState::Running)).await;
                    break;
                }
                Some(SessionCommand::Close) | None => return close_after(events).await,
                Some(other) => other.refuse(DriverError::Unsupported("scripted".to_owned())),
            }
        }
    }
    if words.contains(&"slow") {
        loop {
            match cmds.recv().await {
                Some(SessionCommand::Cancel { .. }) => {
                    stop = StopReason::Cancelled;
                    break;
                }
                Some(SessionCommand::Close) | None => return close_after(events).await,
                Some(other) => other.refuse(DriverError::Unsupported("scripted".to_owned())),
            }
        }
    }
    if let Some(at) = words.iter().position(|word| *word == "write")
        && let Some(name) = words.get(at + 1)
    {
        write_and_commit(cwd, name).await;
    }
    let reply = TranscriptItem::AgentMessage { id: id(), text: "done".to_owned() };
    send(events, SessionEventKind::ItemAdded(reply)).await;
    send(events, SessionEventKind::TurnEnded { stop_reason: stop }).await;
    send(events, SessionEventKind::StateChanged(SessionState::Idle)).await;
    true
}

async fn close_after(events: &Events) -> bool {
    close(events).await;
    false
}

/// Writes `name` and commits it in `cwd`, with an identity from the environment and no global git config.
async fn write_and_commit(cwd: &Path, name: &str) {
    let (cwd, name) = (cwd.to_path_buf(), name.to_owned());
    let done = tokio::task::spawn_blocking(move || {
        std::fs::write(cwd.join(&name), "written by the fake agent\n").expect("write the file");
        for args in [vec!["add", "-A"], vec!["commit", "-q", "-m", "agent work"]] {
            let status = std::process::Command::new("git")
                .current_dir(&cwd)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "Agent")
                .env("GIT_AUTHOR_EMAIL", "agent@example.invalid")
                .env("GIT_COMMITTER_NAME", "Agent")
                .env("GIT_COMMITTER_EMAIL", "agent@example.invalid")
                .args(["-c", "commit.gpgsign=false"])
                .args(&args)
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} in the worktree");
        }
    })
    .await;
    assert!(done.is_ok(), "the agent's git step panicked");
}
