//! Session titles. A title has a source that ranks user over agent over auto over default. An agent-reported title
//! is kept only while the stored source accepts it; the first prompt names a session once, when auto-titles are on.

use std::sync::Arc;

use dirigent_protocol::api::ErrorCode;
use dirigent_store::{Store, StoreError};
use dirigent_types::{SessionEventKind, SessionId, TitleSource, TranscriptItem};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hooks::{HookCtx, SessionHook};
use crate::sessions::{blocking, now_ms};

/// Longest automatic title, in characters, ellipsis included.
pub const AUTO_TITLE_MAX: usize = 60;

/// Longest title a user may set, in characters.
pub const TITLE_MAX: usize = 200;

/// The title hook: names a session from its first prompt.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(AutoTitleHook)
}

/// The title routes. None yet: renaming is served by the commands module.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}

/// Derives an automatic title from a prompt: the first non-empty line, whitespace collapsed, at most
/// [`AUTO_TITLE_MAX`] characters with an ellipsis when cut. `None` if the prompt has no visible text.
#[must_use]
pub fn auto_title_from(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= AUTO_TITLE_MAX {
        return Some(collapsed);
    }
    let head: String = collapsed.chars().take(AUTO_TITLE_MAX - 1).collect();
    Some(format!("{head}…"))
}

/// Checks a user-supplied title: trimmed, 1 to [`TITLE_MAX`] characters, no control characters.
///
/// # Errors
///
/// `BadRequest` when the title is empty, too long or contains a control character.
pub fn validate_title(raw: &str) -> Result<String, HttpError> {
    let title = raw.trim();
    let length = title.chars().count();
    if length == 0 || length > TITLE_MAX {
        return Err(HttpError::new(
            ErrorCode::BadRequest,
            format!("title must be 1 to {TITLE_MAX} characters"),
        ));
    }
    if title.chars().any(char::is_control) {
        return Err(HttpError::new(ErrorCode::BadRequest, "title must not contain control characters"));
    }
    Ok(title.to_owned())
}

/// Applies the agent-title gate to a batch. A `TitleChanged` the stored source refuses is dropped; an accepted one
/// is stored as an agent title and kept. Store failures drop the title rather than store it unchecked.
pub(crate) async fn gate_agent_titles(store: &Arc<Store>, id: &SessionId, batch: &mut Vec<SessionEventKind>) {
    if !batch.iter().any(|kind| matches!(kind, SessionEventKind::TitleChanged(_))) {
        return;
    }
    let store = Arc::clone(store);
    let sid = id.clone();
    let input = batch.clone();
    let result = blocking(move || filter_agent_titles(&store, &sid, input, now_ms())).await;
    match result {
        Ok(kept) => *batch = kept,
        Err(err) => {
            tracing::error!(session = %id, error = %err.0.message, "could not check an agent title");
            batch.retain(|kind| !matches!(kind, SessionEventKind::TitleChanged(_)));
        }
    }
}

/// The synchronous part of [`gate_agent_titles`].
fn filter_agent_titles(
    store: &Store,
    id: &SessionId,
    batch: Vec<SessionEventKind>,
    now: i64,
) -> Result<Vec<SessionEventKind>, StoreError> {
    let mut kept = Vec::with_capacity(batch.len());
    for kind in batch {
        match kind {
            SessionEventKind::TitleChanged(title) => {
                if store.set_title(id, &title, TitleSource::Agent, now)? {
                    kept.push(SessionEventKind::TitleChanged(title));
                }
            }
            other => kept.push(other),
        }
    }
    Ok(kept)
}

/// Names a session from its first prompt. Runs only while the title is still the default and auto-titles are on.
struct AutoTitleHook;

impl SessionHook for AutoTitleHook {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let first_prompt = batch.iter().find_map(|kind| match kind {
                SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. }) => Some(text.clone()),
                _ => None,
            });
            let Some(text) = first_prompt else { return };
            if !ctx.state.settings.get().conversation.auto_title {
                return;
            }
            let Some(title) = auto_title_from(&text) else { return };
            let store = Arc::clone(&ctx.state.store);
            let sid = id.clone();
            let stored = blocking(move || {
                if store.get_title_source(&sid)? != TitleSource::Default {
                    return Ok(None);
                }
                store.set_title(&sid, &title, TitleSource::Auto, now_ms())?;
                Ok(Some(title))
            })
            .await;
            match stored {
                Ok(Some(title)) => {
                    if let Err(err) =
                        ctx.state.sessions.emit(id, vec![SessionEventKind::TitleChanged(title)]).await
                    {
                        tracing::error!(session = %id, error = %err.0.message, "could not publish the auto title");
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::error!(session = %id, error = %err.0.message, "could not store the auto title");
                }
            }
        })
    }
}
