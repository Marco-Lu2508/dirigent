//! Annotation route of the browser service (P4 PB9): the user draws a box over a tab, the service resolves the element
//! under it and keeps the annotation pending for the next prompt. The handler checks the CSRF token and the pairing
//! through `routes::gate`, then acts for the browser session of the paired client.

use std::sync::Arc;

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::AnnotateRequest;
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::{Annotation, Rect, SessionId, TabId};

use super::guard::browser_session;
use super::routes::{BrowserHttpError, from_browser, gate};
use crate::app::AppState;

/// `POST browser/tabs/{tab}/annotations`: adds a pending annotation to a tab the paired client owns.
async fn annotate(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(tab): Path<String>,
    Json(body): Json<AnnotateRequest>,
) -> Result<Json<Annotation>, BrowserHttpError> {
    let browser = gate(&state, &auth, &headers)?;
    ensure_agent_session(&state, &body.session_id).await?;
    let rect = Rect { x: body.x, y: body.y, w: body.w, h: body.h };
    let saved = browser
        .annotate(&browser_session(&auth), &body.session_id, &TabId(tab), rect, &body.note)
        .await
        .map_err(from_browser)?;
    Ok(Json(saved))
}

/// The agent session an annotation is for must exist. Checked before the browser is asked, so an unknown id is refused
/// with `unknown_session` and nothing is read from the page.
pub(super) async fn ensure_agent_session(state: &AppState, id: &SessionId) -> Result<(), BrowserHttpError> {
    let internal =
        || BrowserHttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "browser_error", "browser error");
    let store = Arc::clone(&state.store);
    let target = id.clone();
    let found = tokio::task::spawn_blocking(move || store.get_session(&target))
        .await
        .map_err(|_| internal())?
        .map_err(|_| internal())?;
    match found {
        Some(_) => Ok(()),
        None => Err(BrowserHttpError::new(StatusCode::NOT_FOUND, "unknown_session", "unknown agent session")),
    }
}

/// The annotation routes. Merged into the guarded router by `routes::router`.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::BROWSER_ANNOTATE, post(annotate))
}
