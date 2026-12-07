//! The orchestration routes (CO7), review half: approve, reject and answer, plus the hook that turns a question of an
//! agent into `OrchEvent::QuestionAsked`.
//!
//! `approve` and `reject` are user-only: the caller must be the paired browser user with a valid CSRF token, and
//! the check runs before the service is touched (an agent session gets 403 and nothing is merged). The service checks
//! the actor again.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use dirigent_git::repo::Repo;
use dirigent_git::status::UntrackedMode;
use dirigent_protocol::api::{Ack, GitOperationResponse, QuestionAnswerRequest};
use dirigent_protocol::routes;
use dirigent_sched::tasks::MergeOutcome;
use dirigent_store::AuthSession;
use dirigent_types::git::{HeadInfo, RepoStatus};
use dirigent_types::merge::{ConflictFile, ConflictKind};
use dirigent_types::{GlobalEvent, OrchEvent, SessionEventKind, SessionId, TaskId, TranscriptItem};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::hooks::{HookCtx, SessionHook};
use crate::orch_http::{OrchHttpError, Reply, caller, once, orch, parse, require_user, valid_id};
use crate::sessions::blocking;

type Out = Result<Response, OrchHttpError>;

/// The review routes, and the release of a halted task.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::TASK_APPROVE, post(approve))
        .route(routes::TASK_REJECT, post(reject))
        .route(routes::TASK_ANSWER, post(answer))
        .route(routes::TASK_RELEASE, post(release))
}

/// `POST /api/v1/tasks/{id}/release`: re-queues a task the halt stopped. `423 halted` while the halt is engaged, `409`
/// unless the task is `halted`. The run is not started here: the user starts it with `TASK_RUN`. The user only.
async fn release(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Out {
    let actor = require_user(&headers, &auth)?;
    let task = task_id(&id)?;
    let route = format!("{}#{id}", routes::TASK_RELEASE);
    once(&state, &auth, &headers, &route, &body, || async {
        orch(&state)?.tasks.release(&task, actor)?;
        Ok(Reply::no_content())
    })
    .await
}

fn task_id(text: &str) -> Result<TaskId, OrchHttpError> {
    if valid_id(text) {
        Ok(TaskId::new(text))
    } else {
        Err(OrchHttpError::bad_request("the task id is not valid"))
    }
}

/// `POST /api/v1/tasks/{id}/approve`: merges the task branch. The user only.
async fn approve(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Out {
    let actor = require_user(&headers, &auth)?;
    let task = task_id(&id)?;
    let route = format!("{}#{id}", routes::TASK_APPROVE);
    once(&state, &auth, &headers, &route, &body, || async {
        let outcome = orch(&state)?.tasks.approve(&task, actor).await?;
        Reply::json(&merge_response(&state, &task, outcome).await)
    })
    .await
}

/// `POST /api/v1/tasks/{id}/reject`: drops the task, its worktree and branch. The user only.
async fn reject(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Out {
    let actor = require_user(&headers, &auth)?;
    let task = task_id(&id)?;
    let route = format!("{}#{id}", routes::TASK_REJECT);
    once(&state, &auth, &headers, &route, &body, || async {
        orch(&state)?.tasks.reject(&task, actor).await?;
        Ok(Reply::no_content())
    })
    .await
}

/// `POST /api/v1/tasks/{id}/answer`: hands the user's answer to the agent of a task in `needs_input`. The body names
/// the session; it must be the session of the task's latest run.
async fn answer(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Out {
    let actor = caller(&headers, &auth)?;
    let task = task_id(&id)?;
    let request: QuestionAnswerRequest = parse(&body)?;
    let route = format!("{}#{id}", routes::TASK_ANSWER);
    once(&state, &auth, &headers, &route, &body, || async {
        let services = orch(&state)?;
        let store = state.store.clone();
        let wanted = task.clone();
        let run = blocking(move || store.orch().latest_task_run(&wanted)).await?;
        if run.and_then(|run| run.session) != Some(request.session_id.clone()) {
            return Err(OrchHttpError::new(axum::http::StatusCode::NOT_FOUND, "not_found", "not found"));
        }
        let resolution = request.answer.clone();
        services.tasks.answer(&task, request.request_id.clone(), request.answer, actor).await?;
        let event = OrchEvent::QuestionResolved {
            session: request.session_id,
            request: request.request_id,
            resolution,
        };
        state.hub.publish_global(GlobalEvent::Orch(event));
        Reply::json(&Ack::OK)
    })
    .await
}

/// The response of `approve`. The merge port reports the paths of a stopped merge only, so each conflict is listed as
/// `both_modified`; the status is read from the project's main worktree (an empty one when it cannot be read).
async fn merge_response(state: &AppState, task: &TaskId, outcome: MergeOutcome) -> GitOperationResponse {
    let (completed, conflicts, message) = match outcome {
        MergeOutcome::Clean => (true, Vec::new(), "merged".to_owned()),
        MergeOutcome::Conflicts(paths) => {
            let files = paths.into_iter().map(|path| ConflictFile { path, kind: ConflictKind::BothModified });
            (false, files.collect(), "the merge stopped on conflicts; nothing was changed".to_owned())
        }
    };
    GitOperationResponse { completed, conflicts, message, status: project_status(state, task).await }
}

async fn project_status(state: &AppState, task: &TaskId) -> RepoStatus {
    let store = state.store.clone();
    let wanted = task.clone();
    let path = blocking(move || {
        let Some(row) = store.orch().task_row(&wanted)? else { return Ok(None) };
        Ok(store.get_project(&row.project)?.map(|project| project.path))
    })
    .await
    .ok()
    .flatten();
    if let Some(path) = path
        && let Ok(repo) = Repo::open(state.git.runner(), std::path::Path::new(&path)).await
        && let Ok(status) = repo.status(UntrackedMode::Normal).await
    {
        return status;
    }
    RepoStatus {
        root: String::new(),
        head: HeadInfo {
            branch: None,
            oid: None,
            detached: false,
            unborn: false,
            upstream: None,
            ahead: None,
            behind: None,
        },
        entries: Vec::new(),
        operation: None,
        truncated: false,
        revision: 0,
    }
}

/// Publishes `OrchEvent::QuestionAsked` for every question an agent adds to its transcript.
struct QuestionHook;

impl SessionHook for QuestionHook {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            for kind in batch {
                if let SessionEventKind::ItemAdded(TranscriptItem::Question(request)) = kind {
                    let event = OrchEvent::QuestionAsked { session: id.clone(), request: request.clone() };
                    ctx.state.hub.publish_global(GlobalEvent::Orch(event));
                }
            }
        })
    }
}

/// The question hook, registered in `hooks::all_hooks`.
pub(crate) fn hook() -> std::sync::Arc<dyn SessionHook> {
    std::sync::Arc::new(QuestionHook)
}
