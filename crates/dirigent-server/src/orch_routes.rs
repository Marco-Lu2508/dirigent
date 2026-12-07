//! The orchestration routes (CO7), first half: delegations, the halt, and the task board (list, create, run, diff).
//! The review half (approve, reject, answer) is in `orch_review`.
//!
//! Every route sits behind `guard::require_session` (401 without a paired browser session, CSRF on POST), and the
//! whole group behind one request budget per browser session ([`budget`]). Mutating routes run through
//! [`once`], which makes an `Idempotency-Key` repeatable. Only the browser user may release or engage the halt and
//! choose `sandbox = off`; an agent session (named in the agent-session header) gets 403 there.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post};
use dirigent_protocol::api::{Ack, OrchHaltRequest, TaskListQuery};
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::{Actor, DelegationId, DelegationRequest, SandboxPolicy, TaskDraft, TaskId};

use crate::app::AppState;
use crate::orch_http::{OrchHttpError, Reply, caller, once, orch, parse, require_user, valid_id};
use crate::sessions::blocking;

type Out = Result<Response, OrchHttpError>;

/// The routes of this module and of `orch_review`, with the request budget on the group. The budget layer sits inside
/// `require_session`, so it sees the paired browser session and a request without one never reaches it.
pub(crate) fn router(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(routes::DELEGATION_START, post(delegation_start))
        .route(routes::DELEGATION_STOP, post(delegation_stop))
        .route(routes::TASKS_LIST, get(tasks_list).post(task_create))
        .route(routes::TASK_RUN, post(task_run))
        .route(routes::TASK_DIFF, get(task_diff))
        .route(routes::ORCH_HALT, post(halt))
        .merge(crate::orch_review::router())
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), budget))
}

/// Counts every mutating request of a browser session against its budget per minute; the answer is `429` when it is
/// used up. Reads are not counted.
async fn budget(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    req: Request,
    next: Next,
) -> Response {
    use axum::response::IntoResponse;
    let counted = req.method() != Method::GET;
    if counted && state.orch.as_ref().is_some_and(|orch| !orch.idem.allow(&auth.token_hash)) {
        return OrchHttpError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many requests; slow down",
        )
        .into_response();
    }
    next.run(req).await
}

fn task_id(text: &str) -> Result<TaskId, OrchHttpError> {
    if valid_id(text) {
        Ok(TaskId::new(text))
    } else {
        Err(OrchHttpError::bad_request("the task id is not valid"))
    }
}

/// `POST /api/v1/delegations`: a parent session starts a child. An agent caller may only delegate as itself.
async fn delegation_start(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    body: Bytes,
) -> Out {
    let actor = caller(&headers, &auth)?;
    let request: DelegationRequest = parse(&body)?;
    if matches!(&actor, Actor::Session(session) if *session != request.parent) {
        return Err(OrchHttpError::forbidden("a session may delegate only as itself"));
    }
    once(&state, &auth, &headers, routes::DELEGATION_START, &body, || async {
        let id = orch(&state)?.delegations.start(request).await?;
        Reply::json(&id)
    })
    .await
}

/// `POST /api/v1/delegations/{id}/stop`: stops the child. The user stops any, a session only its own.
async fn delegation_stop(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Out {
    let actor = caller(&headers, &auth)?;
    if !valid_id(&id) {
        return Err(OrchHttpError::bad_request("the delegation id is not valid"));
    }
    let route = format!("{}#{id}", routes::DELEGATION_STOP);
    once(&state, &auth, &headers, &route, &body, || async {
        orch(&state)?.delegations.stop(&DelegationId::new(id), actor).await?;
        Ok(Reply::no_content())
    })
    .await
}

/// `GET /api/v1/tasks?project=`: the tasks of a project, newest first.
async fn tasks_list(State(state): State<AppState>, Query(query): Query<TaskListQuery>) -> Out {
    orch(&state)?;
    let store = state.store.clone();
    let tasks = blocking(move || store.orch().list_tasks(&query.project)).await?;
    Ok(axum::response::IntoResponse::into_response(axum::Json(tasks)))
}

/// `POST /api/v1/tasks`: a draft task. `sandbox = off` needs the user.
async fn task_create(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    body: Bytes,
) -> Out {
    let draft: TaskDraft = parse(&body)?;
    let actor = if draft.sandbox == SandboxPolicy::Off {
        require_user(&headers, &auth)?
    } else {
        caller(&headers, &auth)?
    };
    once(&state, &auth, &headers, routes::TASK_CREATE, &body, || async {
        let id = orch(&state)?.tasks.create(draft, actor).await?;
        Reply::json(&id)
    })
    .await
}

/// `POST /api/v1/tasks/{id}/run`: starts a run in its own worktree.
async fn task_run(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Out {
    let actor = caller(&headers, &auth)?;
    let task = task_id(&id)?;
    let route = format!("{}#{id}", routes::TASK_RUN);
    once(&state, &auth, &headers, &route, &body, || async {
        let run = orch(&state)?.tasks.run(&task, actor).await?;
        Reply::json(&run)
    })
    .await
}

/// `GET /api/v1/tasks/{id}/diff`: the files the latest run changed.
async fn task_diff(State(state): State<AppState>, Path(id): Path<String>) -> Out {
    let task = task_id(&id)?;
    let files = orch(&state)?.tasks.diff(&task).await?;
    Ok(axum::response::IntoResponse::into_response(axum::Json(files)))
}

/// `POST /api/v1/orch/halt`: engages or releases the global halt. The user only.
async fn halt(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    body: Bytes,
) -> Out {
    let actor = require_user(&headers, &auth)?;
    let request: OrchHaltRequest = parse(&body)?;
    once(&state, &auth, &headers, routes::ORCH_HALT, &body, || async {
        let halt = &orch(&state)?.halt;
        if request.engaged {
            let report = halt.engage(actor).await?;
            tracing::warn!(
                stopped = report.stopped.len(),
                failed = report.failed.len(),
                "the global halt was engaged"
            );
        } else {
            halt.release(actor).await?;
            tracing::info!("the global halt was released");
        }
        Reply::json(&Ack::OK)
    })
    .await
}
