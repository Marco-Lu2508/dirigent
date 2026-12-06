//! Share routes (CX10, decision D5): create, list and revoke the share links of a session, and the shared view that
//! anyone with a link can open. Only the shared view is reachable without pairing, so it is rate limited per address
//! and per link, answers unknown, revoked and expired links with the same 404, and sets strict headers on every
//! response it writes.

use std::net::SocketAddr;
use std::time::Instant;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use dirigent_protocol::api::{ErrorCode, ShareList};
use dirigent_protocol::routes;
use dirigent_redact::{SecretSet, redact_text};
use dirigent_store::StoreError;
use dirigent_types::{SessionId, ShareCreated, ShareDraft, ShareId, Transcript};
use sha2::{Digest, Sha256};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::{blocking, now_ms};

/// Milliseconds in one day.
const DAY_MS: i64 = 86_400_000;

/// Content-Security-Policy of the shared page: nothing loads, only inline styles apply.
const PAGE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'";

/// SHA-256 digest of a link token. The server keeps only this digest, never the token.
fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// Writes one audit entry for a share operation. Only the share id is logged, never a token.
fn audit(op: &str, share: &ShareId) {
    tracing::info!(target: "audit", op, share = %share, "share link");
}

/// Writes one audit entry for a refused view. The token is never logged; `reason` says why without naming the link.
fn audit_denied(reason: &str) {
    tracing::info!(target: "audit", op = "share.view", reason, "share view denied");
}

/// Adds the headers every shared-view response carries: no caching, no indexing, no referrer, no sniffing, and the
/// page's own strict policy.
fn secure(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(HeaderName::from_static("x-robots-tag"), HeaderValue::from_static("noindex"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(PAGE_CSP));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// The answer for every refused link: unknown, revoked and expired links all look the same.
fn not_found() -> Response {
    HttpError::new(ErrorCode::NotFound, "share not found").into_response()
}

/// `POST sessions/{id}/shares`: creates a share link. The token is returned once, here, and only its digest is stored.
async fn create(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(draft): Json<ShareDraft>,
) -> Result<Json<ShareCreated>, HttpError> {
    draft.validate().map_err(|err| HttpError::new(ErrorCode::BadRequest, err.to_string()))?;
    let session = SessionId::new(id);
    let token = crate::auth::random_token();
    let hash = digest(&token);
    let expires_at_ms = now_ms() + i64::from(draft.expires_in_days) * DAY_MS;
    let store = state.store.clone();
    let summary = blocking(move || store.create_share(&session, expires_at_ms, &hash)).await?;
    audit("share.create", &summary.id);
    Ok(Json(ShareCreated {
        url: routes::SHARED_VIEW.replace("{token}", &token),
        id: summary.id,
        token_once: token,
        expires_at_ms: summary.expires_at_ms,
    }))
}

/// `GET sessions/{id}/shares`: the share links of a session, newest first. Tokens are never listed.
async fn list(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<ShareList>, HttpError> {
    let session = SessionId::new(id);
    let store = state.store.clone();
    let mut shares = blocking(move || store.list_shares(&session)).await?;
    shares.reverse();
    Ok(Json(ShareList { shares }))
}

/// `DELETE shares/{id}`: revokes a share link at once. A second revoke answers 204 and keeps the first time.
async fn revoke(State(state): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, HttpError> {
    let share = ShareId::new(id);
    let store = state.store.clone();
    let target = share.clone();
    let found = blocking(move || match store.revoke(&target, now_ms()) {
        Ok(()) => Ok(true),
        Err(StoreError::NotFound(_)) => Ok(false),
        Err(err) => Err(err),
    })
    .await?;
    if !found {
        return Err(HttpError::new(ErrorCode::NotFound, "share link not found"));
    }
    audit("share.revoke", &share);
    Ok(StatusCode::NO_CONTENT)
}

/// Renders the transcript of a shared session as one page, then removes any secret-shaped text that slipped in.
fn render_page(title: &str, transcript: &Transcript) -> String {
    let html = dirigent_history::export::render_html(title, transcript);
    redact_text(&html, &SecretSet::new()).into_owned()
}

/// `GET share/{token}`: the shared view. Rate limited per address and per link; a refused link costs two tokens.
async fn view(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(token): Path<String>,
) -> Response {
    let hash = digest(&token);
    if !state.share_limiter.admit(peer.ip(), hash, Instant::now()) {
        audit_denied("rate_limited");
        return secure(HttpError::new(ErrorCode::RateLimited, "too many requests").into_response());
    }
    let store = state.store.clone();
    let now = now_ms();
    let page = blocking(move || -> Result<Option<(String, Transcript)>, StoreError> {
        let Some(session) = store.resolve(&hash, now)? else {
            return Ok(None);
        };
        let Some(info) = store.get_session(&session)? else {
            return Ok(None);
        };
        Ok(Some((info.title, store.load_transcript(&session)?)))
    })
    .await;
    match page {
        Ok(Some((title, transcript))) => {
            let mut response = render_page(&title, &transcript).into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            secure(response)
        }
        Ok(None) => {
            state.share_limiter.charge_failure(peer.ip(), hash, Instant::now());
            audit_denied("unknown, revoked or expired");
            secure(not_found())
        }
        Err(err) => secure(err.into_response()),
    }
}

/// The authenticated share routes: create, list and revoke.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::SHARE_CREATE, post(create).get(list))
        .route(routes::SHARE_REVOKE, delete(revoke))
}

/// The shared view. It is merged outside the pairing guard: it is the one route reachable without a session.
pub(crate) fn public_router() -> Router<AppState> {
    Router::new().route(routes::SHARED_VIEW, get(view))
}
