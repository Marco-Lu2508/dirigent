//! HTTP routes: `/v1/models`, `/v1/chat/completions` (streaming and not), bound to a loopback address only.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::net::TcpListener;

use crate::script::{Cursor, RequestView, Script};
use crate::wire;

/// Errors from starting or running the server.
#[derive(Debug, Error)]
pub enum ServeError {
    /// The address is not a loopback address; the fake never listens on a routable interface.
    #[error("refusing to bind {0}: only loopback addresses are allowed")]
    NotLoopback(SocketAddr),
    /// Binding or serving failed at the socket level.
    #[error("server io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone)]
struct AppState {
    cursor: Arc<Mutex<Cursor>>,
}

/// Builds the router for `script`. Each chat completion request consumes one scripted reply.
pub fn router(script: Script) -> Router {
    let state = AppState { cursor: Arc::new(Mutex::new(Cursor::new(script))) };
    Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .with_state(state)
}

/// Serves `script` on `addr` until the task is dropped. Refuses any non-loopback address.
///
/// # Errors
///
/// Returns [`ServeError::NotLoopback`] for a non-loopback address, or [`ServeError::Io`] when
/// binding or serving fails.
pub async fn serve(addr: SocketAddr, script: Script) -> Result<(), ServeError> {
    if !addr.ip().is_loopback() {
        return Err(ServeError::NotLoopback(addr));
    }
    let listener = TcpListener::bind(addr).await?;
    serve_on(listener, script).await
}

/// Serves `script` on an already bound `listener`. The listener must be bound to loopback.
///
/// # Errors
///
/// Returns [`ServeError::NotLoopback`] for a non-loopback listener, or [`ServeError::Io`] when
/// serving fails.
pub async fn serve_on(listener: TcpListener, script: Script) -> Result<(), ServeError> {
    let addr = listener.local_addr()?;
    if !addr.ip().is_loopback() {
        return Err(ServeError::NotLoopback(addr));
    }
    axum::serve(listener, router(script)).await?;
    Ok(())
}

async fn models(State(state): State<AppState>) -> Json<Value> {
    let cursor = lock(&state);
    let data: Vec<Value> = cursor
        .models()
        .iter()
        .map(|id| json!({ "id": id, "object": "model", "owned_by": "dirigent-fake-llm" }))
        .collect();
    Json(json!({ "object": "list", "data": data }))
}

async fn chat_completions(State(state): State<AppState>, Json(request): Json<Value>) -> Response {
    let model = request.get("model").and_then(Value::as_str).unwrap_or_default().to_owned();
    let streaming = request.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let reply = {
        let mut cursor = lock(&state);
        if !cursor.models().contains(&model) {
            return error(StatusCode::NOT_FOUND, "model_not_found", &model);
        }
        cursor.take_for(&view_of(&request))
    };
    let Some(reply) = reply else {
        return error(StatusCode::CONFLICT, "script_exhausted", "no scripted reply left");
    };
    let id = "chatcmpl-fake";
    if streaming {
        let body = wire::sse_body(id, &model, &reply);
        ([("content-type", "text/event-stream")], body).into_response()
    } else {
        Json(wire::completion_json(id, &model, &reply)).into_response()
    }
}

fn error(status: StatusCode, code: &str, detail: &str) -> Response {
    let body = json!({ "error": { "message": detail, "type": code, "code": code } });
    (status, Json(body)).into_response()
}

/// Locks the cursor. A poisoned lock only means an earlier request panicked; the cursor data is
/// still valid, so the fake keeps serving.
fn lock(state: &AppState) -> std::sync::MutexGuard<'_, Cursor> {
    state.cursor.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The text of a message `content`: a string, or the `text` parts of a content array.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

/// What the script conditions look at in a chat completion request.
fn view_of(request: &Value) -> RequestView {
    let messages = request.get("messages").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let role = |m: &Value| m.get("role").and_then(Value::as_str).unwrap_or_default().to_owned();
    let content = |m: &Value| m.get("content").map_or_default(text_of);
    RequestView {
        last_user: messages.iter().rev().find(|m| role(m) == "user").map_or_default(content),
        system: messages.iter().find(|m| role(m) == "system").map_or_default(content),
        tool_result_for: messages
            .last()
            .filter(|m| role(m) == "tool")
            .and_then(|m| m.get("tool_call_id").and_then(Value::as_str).map(str::to_owned)),
    }
}
