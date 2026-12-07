//! Browser calls of the task board (P3, CO10). Every mutating call sends the CSRF header and a fresh
//! `Idempotency-Key`, one per user action. Errors are fixed notices or the server's status, never request text.
//! Compiles for wasm32 only; the DOM parts were not executed.

use dirigent_protocol::api::GitOperationResponse;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_types::{DiffFiles, ProjectId, TaskDraft, TaskId, TaskSummary};
use gloo_net::http::Request;
use serde::Serialize;
use serde::de::DeserializeOwned;
use web_sys::RequestCredentials;

use crate::api::CommandError;

/// The fixed notice of a failed task call.
pub const TASK_FAILED: &str = "Task request failed";

/// Header that carries the idempotency key of a mutating call (the server reads it lowercase).
const IDEMPOTENCY_HEADER: &str = "idempotency-key";

/// Fills the `{id}` placeholder of a route.
fn task_path(route: &str, task: &TaskId) -> String {
    route.replace("{id}", task.as_str())
}

/// A transport or decode failure with no server status.
fn transport() -> CommandError {
    CommandError { status: 0, message: TASK_FAILED.to_owned() }
}

/// `GET` and decode the JSON body.
async fn get_json<R: DeserializeOwned>(url: &str) -> Result<R, CommandError> {
    let response =
        Request::get(url).credentials(RequestCredentials::Include).send().await.map_err(|_| transport())?;
    if !response.ok() {
        return Err(CommandError { status: response.status(), message: TASK_FAILED.to_owned() });
    }
    response.json::<R>().await.map_err(|_| transport())
}

/// `POST` a JSON body with the CSRF token and the idempotency key, and decode the JSON answer.
async fn post_keyed<B, R>(url: &str, csrf: &str, key: &str, body: &B) -> Result<R, CommandError>
where
    B: Serialize + ?Sized,
    R: DeserializeOwned,
{
    let request = Request::post(url)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .header(IDEMPOTENCY_HEADER, key)
        .json(body)
        .map_err(|_| transport())?;
    let response = request.send().await.map_err(|_| transport())?;
    if !response.ok() {
        return Err(CommandError { status: response.status(), message: TASK_FAILED.to_owned() });
    }
    response.json::<R>().await.map_err(|_| transport())
}

/// Lists the tasks of `project`.
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure, non-2xx status or an undecodable body.
pub async fn list_tasks(project: &ProjectId) -> Result<Vec<TaskSummary>, CommandError> {
    let url = format!("{}?project={}", routes::TASKS_LIST, project.as_str());
    get_json(&url).await
}

/// Fetches the diff of a task's worktree against its base commit.
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure, non-2xx status or an undecodable body.
pub async fn load_diff(task: &TaskId) -> Result<DiffFiles, CommandError> {
    get_json(&task_path(routes::TASK_DIFF, task)).await
}

/// Creates a task on the board; the answer is the new task id.
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure or a non-2xx status.
pub async fn create_task(csrf: &str, key: &str, draft: &TaskDraft) -> Result<TaskId, CommandError> {
    post_keyed(routes::TASK_CREATE, csrf, key, draft).await
}

/// Runs a task in its worktree.
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure or a non-2xx status.
pub async fn run_task(csrf: &str, key: &str, task: &TaskId) -> Result<serde_json::Value, CommandError> {
    post_keyed(&task_path(routes::TASK_RUN, task), csrf, key, &serde_json::json!({})).await
}

/// Approves a task (user only; the server checks the paired browser).
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure or a non-2xx status.
pub async fn approve_task(
    csrf: &str,
    key: &str,
    task: &TaskId,
) -> Result<GitOperationResponse, CommandError> {
    post_keyed(&task_path(routes::TASK_APPROVE, task), csrf, key, &serde_json::json!({})).await
}

/// Releases a halted task (user only). The server answers 204 with no body.
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure or a non-2xx status (`423` while the halt is engaged).
pub async fn release_task(csrf: &str, key: &str, task: &TaskId) -> Result<(), CommandError> {
    let request = Request::post(&task_path(routes::TASK_RELEASE, task))
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .header(IDEMPOTENCY_HEADER, key)
        .json(&serde_json::json!({}))
        .map_err(|_| transport())?;
    let response = request.send().await.map_err(|_| transport())?;
    if response.ok() {
        Ok(())
    } else {
        Err(CommandError { status: response.status(), message: TASK_FAILED.to_owned() })
    }
}

/// Rejects a task (user only). The server answers 204 with no body.
///
/// # Errors
///
/// Returns [`CommandError`] on transport failure or a non-2xx status.
pub async fn reject_task(csrf: &str, key: &str, task: &TaskId) -> Result<(), CommandError> {
    let request = Request::post(&task_path(routes::TASK_REJECT, task))
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .header(IDEMPOTENCY_HEADER, key)
        .json(&serde_json::json!({}))
        .map_err(|_| transport())?;
    let response = request.send().await.map_err(|_| transport())?;
    if response.ok() {
        Ok(())
    } else {
        Err(CommandError { status: response.status(), message: TASK_FAILED.to_owned() })
    }
}
