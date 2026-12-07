//! Page-share route of the browser service (P4 PB10): the console errors and snapshot of a tab, kept pending for the
//! next prompt of an agent session. The handler checks the CSRF token and the pairing through `routes::gate`, then acts
//! for the browser session of the paired client.

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use dirigent_browser::BrowserError;
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::{PageShare, SessionId, TabId};
use serde::Deserialize;

use super::annotations::ensure_agent_session;
use super::guard::browser_session;
use super::routes::{BrowserHttpError, client_prefix, from_browser, gate};
use crate::app::AppState;

/// Console errors a share carries from the route. The service still caps the value at its own limit.
const SHARE_ERRORS: usize = 10;

/// Body of the share route: the agent session whose next prompt carries the share.
#[derive(Debug, Deserialize)]
pub struct ShareBody {
    /// The agent session the share is for. It must exist.
    pub session_id: SessionId,
}

/// `POST browser/tabs/{tab}/share`: reads the page's console errors and snapshot and keeps them pending for the next
/// prompt of the agent session. One `browser.page.share` audit row per success.
async fn share(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(tab): Path<String>,
    Json(body): Json<ShareBody>,
) -> Result<Json<PageShare>, BrowserHttpError> {
    let browser = gate(&state, &auth, &headers)?;
    ensure_agent_session(&state, &body.session_id).await?;
    let owner = browser_session(&auth);
    let tab = TabId(tab);
    let page = browser.share_page(&owner, &tab, SHARE_ERRORS).await.map_err(share_error)?;
    browser.add_share(&owner, &body.session_id, page.clone()).await.map_err(from_browser)?;
    tracing::info!(
        target: "audit",
        op = "browser.page.share",
        client = %client_prefix(&auth),
        tab = %tab.0,
        "browser page shared"
    );
    Ok(Json(page))
}

/// A tab of another session is refused as forbidden, not as unknown, so a client cannot tell whether the id exists.
fn share_error(err: BrowserError) -> BrowserHttpError {
    match err {
        BrowserError::UnknownTab(_) => {
            BrowserHttpError::new(StatusCode::FORBIDDEN, "forbidden", "tab belongs to another session")
        }
        other => from_browser(other),
    }
}

/// The share route. Merged into the browser router by `routes::router`.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::BROWSER_SHARE, post(share))
}
