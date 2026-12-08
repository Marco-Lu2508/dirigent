//! Send and queue actions: prompt, queue, steer, and the queue routes (edit, reorder, remove, clear, resume).
//!
//! Requests run in the background. A failure reaches the caller as text for the composer's inline error. The
//! queue answer updates the open session's detail at once; the server also sends `QueueChanged`.

use dirigent_protocol::api::{
    Ack, CreateSessionRequest, PromptRequest, QueueAddRequest, QueueItemRef, QueueReorderRequest,
    QueueResponse, QueueUpdateRequest, SessionRef, SteerRequest, SteerResponse,
};
use dirigent_protocol::routes;
use dirigent_types::{AgentId, AttachmentId, ProjectId, QueueItemId, QueueState, SessionId, SessionInfo};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;

use crate::actions::load_transcript;
use crate::api::{CommandError, post};
use crate::app::Ctx;
use crate::sidebar_sessions::create_request;

/// Which send the composer asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendKind {
    /// Start a turn in an idle session.
    Prompt,
    /// Add to the queue behind the running turn.
    Queue,
    /// Deliver into the running turn.
    Steer,
}

/// The text shown for a failed send. `unsupported` (422) is shown verbatim; for a queue add, `conflict` (409) gives
/// the queue message.
#[must_use]
pub fn error_text(kind: SendKind, status: u16, message: &str) -> String {
    match status {
        409 if kind == SendKind::Queue => "The queue is not empty.".to_owned(),
        _ => message.to_owned(),
    }
}

/// The CSRF token from the last bootstrap; empty before it.
fn csrf(ctx: Ctx) -> String {
    ctx.csrf.get_untracked()
}

fn open_session(ctx: Ctx) -> Option<SessionId> {
    ctx.state.with_untracked(|s| s.open.clone())
}

/// Stores a queue returned by the server into the open session's detail.
pub fn store_queue(ctx: Ctx, session_id: &SessionId, queue: QueueState) {
    ctx.state.update(|s| s.details.entry(session_id.clone()).or_default().queue = queue);
}

/// Sends the draft as a prompt, a queued message or a steer. `done` gets `Ok` once the server accepted it (the
/// composer clears the draft then) or the error text.
pub fn send(
    ctx: Ctx,
    kind: SendKind,
    text: String,
    attachments: Vec<AttachmentId>,
    done: Callback<Result<(), String>>,
) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    spawn_local(async move {
        let token = csrf(ctx);
        let token = Some(token.as_str());
        let outcome: Result<Option<QueueState>, CommandError> = match kind {
            SendKind::Prompt => {
                let body = PromptRequest { session_id: session_id.clone(), text, attachments };
                post::<_, Ack>(routes::PROMPT, token, &body).await.map(|_| None)
            }
            SendKind::Steer => {
                let body = SteerRequest { session_id: session_id.clone(), text, attachments };
                post::<_, SteerResponse>(routes::STEER, token, &body).await.map(|_| None)
            }
            SendKind::Queue => {
                let body = QueueAddRequest { session_id: session_id.clone(), text, attachments };
                post::<_, QueueResponse>(routes::QUEUE_ADD, token, &body).await.map(|r| Some(r.queue))
            }
        };
        match outcome {
            Ok(queue) => {
                if let Some(queue) = queue {
                    store_queue(ctx, &session_id, queue);
                }
                done.run(Ok(()));
            }
            Err(err) => done.run(Err(error_text(kind, err.status, &err.message))),
        }
    });
}

/// Creates a new session for `agent_id` (optionally in `project_id`), opens it, and immediately sends the first
/// prompt + attachments from the Welcome draft composer.
pub fn send_draft(
    ctx: Ctx,
    agent_id: AgentId,
    project_id: Option<ProjectId>,
    text: String,
    attachments: Vec<AttachmentId>,
    done: Callback<Result<(), String>>,
) {
    let request: CreateSessionRequest = create_request(agent_id, project_id);
    spawn_local(async move {
        let token = csrf(ctx);
        let created =
            match post::<_, SessionInfo>(routes::CREATE_SESSION, Some(token.as_str()), &request).await {
                Ok(info) => info,
                Err(err) => {
                    done.run(Err(err.message));
                    return;
                }
            };
        let session_id = created.id.clone();
        ctx.state.update(|s| {
            s.sessions.retain(|known| known.id != created.id);
            s.sessions.insert(0, created);
            s.open = Some(session_id.clone());
        });
        load_transcript(ctx, session_id.clone()).await;
        let body = PromptRequest { session_id, text, attachments };
        match post::<_, Ack>(routes::PROMPT, Some(token.as_str()), &body).await {
            Ok(_) => done.run(Ok(())),
            Err(err) => done.run(Err(err.message)),
        }
    });
}

/// Calls a queue route and stores the returned queue. A failure goes to the error banner.
fn queue_call<B>(ctx: Ctx, path: &'static str, body: B, session_id: SessionId)
where
    B: Serialize + 'static,
{
    spawn_local(async move {
        let token = csrf(ctx);
        match post::<_, QueueResponse>(path, Some(token.as_str()), &body).await {
            Ok(response) => store_queue(ctx, &session_id, response.queue),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Replaces the text of a queued message.
pub fn edit_item(ctx: Ctx, item_id: QueueItemId, text: String) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    let body = QueueUpdateRequest { session_id: session_id.clone(), item_id, text };
    queue_call(ctx, routes::QUEUE_UPDATE, body, session_id);
}

/// Removes a queued message.
pub fn remove_item(ctx: Ctx, item_id: QueueItemId) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    let body = QueueItemRef { session_id: session_id.clone(), item_id };
    queue_call(ctx, routes::QUEUE_REMOVE, body, session_id);
}

/// Sends the full new order of the queue.
pub fn reorder(ctx: Ctx, order: Vec<QueueItemId>) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    let body = QueueReorderRequest { session_id: session_id.clone(), order };
    queue_call(ctx, routes::QUEUE_REORDER, body, session_id);
}

/// Empties the queue.
pub fn clear(ctx: Ctx) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    let body = SessionRef { session_id: session_id.clone() };
    queue_call(ctx, routes::QUEUE_CLEAR, body, session_id);
}

/// Resumes a paused queue.
pub fn resume(ctx: Ctx) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    let body = SessionRef { session_id: session_id.clone() };
    queue_call(ctx, routes::QUEUE_RESUME, body, session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_text_is_shown_verbatim() {
        let text = "This agent does not accept images.";
        assert_eq!(error_text(SendKind::Steer, 422, text), text);
        assert_eq!(error_text(SendKind::Queue, 422, text), text);
    }

    #[test]
    fn conflict_on_a_queue_add_gives_the_queue_message() {
        assert_eq!(error_text(SendKind::Queue, 409, "stale"), "The queue is not empty.");
        assert_eq!(error_text(SendKind::Prompt, 409, "busy"), "busy");
    }
}
