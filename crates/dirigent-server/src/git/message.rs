//! Commit-message generation (GIT24): starts the commit-message agent in an empty scratch directory, sends the prompt
//! built from the staged change, collects the answer and cancels permission requests. The repository is never the
//! agent's working directory. The scratch directory and the run slot are released when the call ends, however it ends.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_drivers::{AgentDriver, SessionCommand, SessionHandle, StartSession};
use dirigent_git::message::{MessageInput, build_message_prompt, clean_message};
use dirigent_protocol::api::{
    Ack, ErrorCode, GitCommitMessageCancel, GitCommitMessageRequest, GitCommitMessageResponse,
    ListSessionsRequest, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::{AgentId, SessionEventKind, TranscriptItem};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::GitService;
use super::relock;
use super::resolve::resolve;
use crate::app::AppState;
use crate::error::HttpError;

/// How long one generation may take once the agent is started; then the session is closed and the call fails.
const RUN_TIMEOUT: Duration = Duration::from_secs(90);
/// Generations that may run at once, server-wide.
const MAX_RUNS: usize = 2;
/// Shortest and longest accepted `request_id`.
const ID_MIN: usize = 8;
const ID_MAX: usize = 64;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::GIT_COMMIT_MESSAGE, post(generate))
        .route(routes::GIT_COMMIT_MESSAGE_CANCEL, post(cancel))
}

/// `POST /api/v1/git/commit-message`: the proposed message for the staged change (or the given paths).
async fn generate(
    State(state): State<AppState>,
    Json(req): Json<GitCommitMessageRequest>,
) -> Result<Json<GitCommitMessageResponse>, HttpError> {
    validate_id(&req.request_id)?;
    let token = CancellationToken::new();
    let mut run = Run::reserve(&state.git, &req.request_id, token.clone())?;
    let response = run_message(&state, &req, &mut run, &token).await?;
    Ok(Json(response))
}

/// `POST /api/v1/git/commit-message/cancel`: cancels the running generation with this id. Unknown ids are acknowledged too.
async fn cancel(State(state): State<AppState>, Json(req): Json<GitCommitMessageCancel>) -> Json<Ack> {
    let token = relock(&state.git.msg_runs).get(&req.request_id).cloned();
    if let Some(token) = token {
        token.cancel();
    }
    Json(Ack::OK)
}

/// The generation itself, after the run slot is reserved.
async fn run_message(
    state: &AppState,
    req: &GitCommitMessageRequest,
    run: &mut Run,
    token: &CancellationToken,
) -> Result<GitCommitMessageResponse, HttpError> {
    let resolved = resolve(state, &req.repo).await?;
    let agent = pick_agent(state, req).await?;
    let paths = (!req.paths.is_empty()).then_some(req.paths.as_slice());
    let input = resolved.repo.message_input(paths).await?;
    if input.files.is_empty() {
        return Err(HttpError::new(ErrorCode::BadRequest, "nothing to commit"));
    }
    let instructions = state.settings.get().git.commit_message_instructions.clone();
    let prompt = build_message_prompt(&MessageInput {
        branch: input.branch.as_deref(),
        files: &input.files,
        recent_subjects: &input.recent_subjects,
        instructions: &instructions,
    });

    let scratch = scratch_dir(state, &req.request_id)?;
    run.scratch = Some(scratch.clone());
    let prepared = state.sessions.prepare_agent(&agent, &scratch, Some(false)).await?;
    let answer = converse(prepared.driver.as_ref(), &scratch, prompt.text, token).await?;

    let message = clean_message(&answer);
    if message.is_empty() {
        return Err(unavailable("the agent returned no message"));
    }
    Ok(GitCommitMessageResponse { message, truncated_files: prompt.truncated_files })
}

/// The agent that writes the message: the request's, else the setting's, else the agent of the most recently updated
/// active session in the same project.
async fn pick_agent(state: &AppState, req: &GitCommitMessageRequest) -> Result<AgentId, HttpError> {
    if let Some(agent) = &req.agent_id {
        return Ok(agent.clone());
    }
    if let Some(agent) = state.settings.get().git.commit_message_agent.clone() {
        return Ok(agent);
    }
    let recent = state.sessions.list(ListSessionsRequest::default()).await?;
    let project = match &req.repo {
        RepoRef::Project { project_id, .. } => Some(project_id.clone()),
        RepoRef::Session { session_id, .. } => recent
            .iter()
            .find(|session| session.id == *session_id)
            .and_then(|session| session.project_id.clone()),
    };
    let Some(project) = project else {
        return Err(HttpError::new(ErrorCode::BadRequest, "no agent configured"));
    };
    recent
        .into_iter()
        .find(|session| session.project_id.as_ref() == Some(&project) && session.archived_at_ms.is_none())
        .map(|session| session.agent_id)
        .ok_or_else(|| HttpError::new(ErrorCode::BadRequest, "no agent configured"))
}

/// Starts the agent in `scratch`, sends the prompt and returns the answer text. The session is closed on every path.
async fn converse(
    driver: &dyn AgentDriver,
    scratch: &Path,
    text: String,
    token: &CancellationToken,
) -> Result<String, HttpError> {
    let started = tokio::select! {
        () = token.cancelled() => return Err(cancelled()),
        result = driver.start_session(StartSession::new(scratch)) => result,
    };
    let mut handle = started.map_err(|err| crate::commands::driver_error(&err))?;
    let outcome = tokio::select! {
        () = token.cancelled() => Err(cancelled()),
        result = tokio::time::timeout(RUN_TIMEOUT, exchange(&mut handle, text)) => match result {
            Ok(answer) => answer,
            Err(_elapsed) => Err(unavailable("the agent did not answer in time")),
        },
    };
    let _ = handle.commands.send(SessionCommand::Close).await;
    outcome
}

/// One prompt and its turn: collects the agent's answer text; permission requests are answered with a cancel.
async fn exchange(handle: &mut SessionHandle, text: String) -> Result<String, HttpError> {
    let (accepted, accepted_rx) = oneshot::channel();
    handle
        .commands
        .send(SessionCommand::Prompt { text, accepted })
        .await
        .map_err(|_| unavailable("the agent session ended"))?;
    accepted_rx
        .await
        .map_err(|_| unavailable("the agent session ended"))?
        .map_err(|err| crate::commands::driver_error(&err))?;

    let mut answer = String::new();
    while let Some(event) = handle.events.recv().await {
        match event {
            SessionEventKind::AgentMessageChunk { text, .. } => answer.push_str(&text),
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request)) => {
                // The reply just confirms the answer landed; the resolution itself arrives as an event.
                let (reply, _answer) = oneshot::channel();
                handle
                    .commands
                    .send(SessionCommand::AnswerPermission { request_id: request.id, option_id: None, reply })
                    .await
                    .map_err(|_| unavailable("the agent session ended"))?;
            }
            SessionEventKind::TurnEnded { .. } => return Ok(answer),
            _ => {}
        }
    }
    Err(unavailable("the agent session ended"))
}

/// A fresh empty directory `<data_dir>/git-scratch/<request_id>`. The id was validated, so it is one path component.
fn scratch_dir(state: &AppState, request_id: &str) -> Result<PathBuf, HttpError> {
    let dir = state.config.data_dir.join("git-scratch").join(request_id);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| {
        tracing::error!(target: "git", error = %err, "could not create the commit-message scratch directory");
        HttpError::internal()
    })?;
    Ok(dir)
}

/// Rejects a `request_id` that is too short, too long, or has characters outside ASCII letters, digits and `-`.
fn validate_id(id: &str) -> Result<(), HttpError> {
    let length_ok = (ID_MIN..=ID_MAX).contains(&id.len());
    if length_ok && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::BadRequest, "request_id must be 8 to 64 letters, digits or '-'"))
    }
}

fn unavailable(why: &str) -> HttpError {
    HttpError::new(ErrorCode::AgentUnavailable, why)
}

fn cancelled() -> HttpError {
    HttpError::new(ErrorCode::Conflict, "cancelled")
}

/// A reserved run slot. Dropping it frees the slot and removes the scratch directory, whatever the outcome.
struct Run {
    svc: Arc<GitService>,
    id: String,
    scratch: Option<PathBuf>,
}

impl Run {
    /// Reserves the slot of `id`. The same id twice gives 409; more than [`MAX_RUNS`] runs give 429.
    fn reserve(svc: &Arc<GitService>, id: &str, token: CancellationToken) -> Result<Self, HttpError> {
        let mut runs = relock(&svc.msg_runs);
        if runs.contains_key(id) {
            return Err(HttpError::new(
                ErrorCode::Conflict,
                "a generation with this request_id is already running",
            ));
        }
        if runs.len() >= MAX_RUNS {
            return Err(HttpError::new(
                ErrorCode::RateLimited,
                "too many commit-message generations are running",
            ));
        }
        runs.insert(id.to_owned(), token);
        Ok(Self { svc: Arc::clone(svc), id: id.to_owned(), scratch: None })
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        relock(&self.svc.msg_runs).remove(&self.id);
        if let Some(dir) = self.scratch.take()
            && let Err(err) = std::fs::remove_dir_all(&dir)
        {
            tracing::warn!(target: "git", error = %err, "could not remove the commit-message scratch directory");
        }
    }
}
