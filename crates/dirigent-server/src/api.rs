//! HTTP handlers for the `/api/v1` routes. Part 1: pairing, logout, bootstrap and listings.

use std::net::{IpAddr, SocketAddr};

use axum::Json;
use axum::extract::{ConnectInfo, Extension, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use dirigent_protocol::api::{
    Ack, AgentsResponse, BootstrapResponse, CreateSessionRequest, ErrorCode, ListSessionsRequest,
    PairRequest, PermissionAnswerRequest, PromptRequest, RenameSessionRequest, SessionRef, SessionsResponse,
    TranscriptResponse,
};
use dirigent_protocol::{PROTOCOL_VERSION, SESSION_COOKIE};
use dirigent_store::AuthSession;

use crate::app::AppState;
use crate::auth::{TOKEN_HASH_SETTING, random_token, sha256_hex, verify_token};
use crate::error::HttpError;
use crate::sessions::{NewSession, blocking, now_ms};

/// The fixed reason reported in the bootstrap when no browser service is wired in. Carries no path or secret.
pub(crate) const BROWSER_UNAVAILABLE_REASON: &str = "no headless browser configured";

/// The client address used for rate limiting: the peer, or the first `X-Forwarded-For` entry when proxies are trusted.
fn client_addr(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    if state.config.trust_proxy {
        let forwarded = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .and_then(|first| first.trim().parse::<IpAddr>().ok());
        if let Some(addr) = forwarded {
            return addr;
        }
    }
    peer.ip()
}

/// Builds the `Set-Cookie` value for the browser session.
fn session_cookie(state: &AppState, value: &str, max_age_secs: u64) -> Result<HeaderValue, HttpError> {
    let secure = if state.config.secure_cookies { "; Secure" } else { "" };
    let line = format!(
        "{SESSION_COOKIE}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age_secs}{secure}"
    );
    HeaderValue::from_str(&line).map_err(|_| HttpError::internal())
}

/// Writes one audit entry (ARCHITECTURE §6: authentication, permission answers and destructive operations are
/// audited). Audit lines carry an address and an outcome, never a token or a cookie value.
fn audit(op: &str, result: &str, addr: IpAddr) {
    tracing::info!(target: "audit", op, result, addr = %addr, "auth operation");
}

/// `POST /api/v1/pair`: exchanges the access token for a browser session cookie.
///
/// # Errors
///
/// `RateLimited` after five attempts in a minute from one address, `Unauthorized` for a wrong token,
/// `Internal` when no token hash is stored or storage fails.
pub async fn pair(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<PairRequest>,
) -> Result<Response, HttpError> {
    let addr = client_addr(&state, peer, &headers);
    if !state.pair_limiter.allow(addr, std::time::Instant::now()) {
        audit("auth.pair", "rate_limited", addr);
        return Err(HttpError::new(ErrorCode::RateLimited, "too many pairing attempts, try again later"));
    }
    // An empty token never pairs. Refused before the stored hash is read or any hashing runs.
    if req.token.is_empty() {
        audit("auth.pair", "denied", addr);
        return Err(HttpError::new(ErrorCode::Unauthorized, "wrong access token"));
    }
    let store = state.store.clone();
    let stored = blocking(move || store.get_setting(TOKEN_HASH_SETTING)).await?;
    let phc = stored.and_then(|v| v.as_str().map(str::to_owned)).ok_or_else(HttpError::internal)?;
    // Argon2 is CPU-bound: verify on the blocking pool, not on the runtime.
    let token = req.token;
    let ok = tokio::task::spawn_blocking(move || verify_token(&token, &phc))
        .await
        .map_err(|_| HttpError::internal())?;
    if !ok {
        audit("auth.pair", "denied", addr);
        return Err(HttpError::new(ErrorCode::Unauthorized, "wrong access token"));
    }
    let cookie = random_token();
    let csrf = random_token();
    let now = now_ms();
    let ttl = state.config.session_ttl;
    let ttl_ms = i64::try_from(ttl.as_millis()).unwrap_or(i64::MAX);
    let digest = sha256_hex(&cookie);
    let store = state.store.clone();
    let csrf_for_store = csrf.clone();
    blocking(move || store.create_auth_session(&digest, &csrf_for_store, now, ttl_ms)).await?;
    audit("auth.pair", "ok", addr);
    let value = session_cookie(&state, &cookie, ttl.as_secs())?;
    let mut response = (axum::http::StatusCode::OK, Json(Ack::OK)).into_response();
    response.headers_mut().append(header::SET_COOKIE, value);
    Ok(response)
}

/// `POST /api/v1/logout`: deletes the browser session and clears its cookie.
///
/// # Errors
///
/// `Internal` if the session cannot be deleted.
pub async fn logout(
    State(state): State<AppState>,
    Extension(session): Extension<AuthSession>,
) -> Result<Response, HttpError> {
    let store = state.store.clone();
    let digest = session.token_hash.clone();
    blocking(move || store.delete_auth_session(&digest)).await?;
    tracing::info!(target: "audit", op = "auth.logout", result = "ok", "browser session ended");
    let cleared = session_cookie(&state, "", 0)?;
    let mut response = Json(Ack::OK).into_response();
    response.headers_mut().append(header::SET_COOKIE, cleared);
    Ok(response)
}

/// `POST /api/v1/bootstrap`: everything the UI needs for its first screen, including the CSRF token.
///
/// # Errors
///
/// `Internal` if the session list cannot be read.
pub async fn bootstrap(
    State(state): State<AppState>,
    Extension(session): Extension<AuthSession>,
) -> Result<Json<BootstrapResponse>, HttpError> {
    // Sequence first, snapshot second (subscribe-first): events published while the lists load sit
    // after the returned sequence and reach the client through its subscription from there. Reading
    // the sequence after the snapshot would fold those events into the sequence without delivering
    // them — a silent gap the client cannot detect.
    let event_seq = state.hub.server_seq();
    let sessions = list_sessions_blocking(&state).await?;
    // Honest browser availability: the binary wires no browser service in, so the bootstrap says so — with a
    // fixed reason and an empty session — instead of handing the client a session whose every action ends in 503.
    let browser_available = state.browser.is_some();
    let (browser_session, browser_unavailable_reason) = if browser_available {
        (crate::browser::guard::browser_session(&session).to_string(), None)
    } else {
        (String::new(), Some(BROWSER_UNAVAILABLE_REASON.to_owned()))
    };
    Ok(Json(BootstrapResponse {
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol_version: PROTOCOL_VERSION,
        csrf_token: session.csrf_token,
        agents: state.sessions.agents(),
        sessions,
        event_seq,
        // Projects, settings and script runs come from their services; CV-15 and CV-16 fill those in.
        projects: crate::projects::snapshot(&state),
        settings: (*state.settings.get()).clone(),
        runs: crate::scripts::snapshot(&state),
        browser_session,
        browser_available,
        browser_unavailable_reason,
    }))
}

/// `POST /api/v1/agents/list`: configured agents.
pub async fn list_agents(State(state): State<AppState>) -> Json<AgentsResponse> {
    Json(AgentsResponse { agents: state.sessions.agents() })
}

/// `POST /api/v1/sessions/list`: sessions, most recently updated first.
///
/// # Errors
///
/// `Internal` if the sessions cannot be read.
pub async fn list_sessions(
    State(state): State<AppState>,
    Json(req): Json<ListSessionsRequest>,
) -> Result<Json<SessionsResponse>, HttpError> {
    Ok(Json(SessionsResponse { sessions: state.sessions.list(req).await? }))
}

/// Reads the active session list (bootstrap shows active sessions only).
async fn list_sessions_blocking(state: &AppState) -> Result<Vec<dirigent_types::SessionInfo>, HttpError> {
    state.sessions.list(ListSessionsRequest::default()).await
}

/// `POST /api/v1/sessions/create`: starts a session on an agent.
///
/// # Errors
///
/// `NotFound` for an unknown agent, `AgentUnavailable` for one that failed preflight, `Internal` for storage errors.
pub async fn create_session(
    State(state): State<AppState>,
    Json(req): Json<CreateSessionRequest>,
) -> Result<Json<dirigent_types::SessionInfo>, HttpError> {
    let request = NewSession {
        agent_id: req.agent_id,
        cwd: req.cwd,
        project_id: req.project_id,
        profile: req.profile,
        resume: req.resume,
        sandbox: req.sandbox,
    };
    let info = state.sessions.create_with(request).await?;
    Ok(Json(info))
}

/// `POST /api/v1/sessions/transcript`: the folded transcript and the event sequence it reflects.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Internal` for storage errors.
pub async fn get_transcript(
    State(state): State<AppState>,
    Json(req): Json<SessionRef>,
) -> Result<Json<TranscriptResponse>, HttpError> {
    Ok(Json(state.sessions.transcript(&req.session_id).await?))
}

/// `POST /api/v1/sessions/prompt`: sends a prompt into a session.
///
/// A pending terminal attachment of the session is prepended to the text as a delimited context block. It is taken
/// before the send and put back only when the prompt is refused, so the next accepted prompt carries it once.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` while a turn runs, `AgentUnavailable` if the agent fails.
pub async fn prompt(
    State(state): State<AppState>,
    Json(req): Json<PromptRequest>,
) -> Result<Json<Ack>, HttpError> {
    let PromptRequest { session_id, text, attachments } = req;
    let pending = state.terminals.take_pending(&session_id);
    let sent = match &pending {
        Some(pending) => crate::terminals::with_attachment(pending, &text),
        None => text,
    };
    match crate::commands::prompt(&state, &session_id, sent, attachments).await {
        Ok(()) => Ok(Json(Ack::OK)),
        Err(err) => {
            if let Some(pending) = pending {
                state.terminals.restore_pending(session_id, pending);
            }
            Err(err)
        }
    }
}

/// `POST /api/v1/sessions/cancel`: cancels the running turn.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` if it has ended.
pub async fn cancel(
    State(state): State<AppState>,
    Json(req): Json<SessionRef>,
) -> Result<Json<Ack>, HttpError> {
    state.sessions.cancel(&req.session_id).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/permission`: answers a permission request.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` if it has ended.
pub async fn answer_permission(
    State(state): State<AppState>,
    Json(req): Json<PermissionAnswerRequest>,
) -> Result<Json<Ack>, HttpError> {
    // Permission decisions are audited (ARCHITECTURE §6): the session, the request and the chosen option are
    // the decision record; no prompt or tool content is logged. `option_id=None` is the cancel decision.
    let decision = req.option_id.clone().unwrap_or_else(|| "cancel".to_owned());
    match state
        .sessions
        .answer_permission(&req.session_id, req.request_id.clone(), req.option_id.clone())
        .await
    {
        Ok(()) => {
            tracing::info!(
                target: "audit",
                op = "permission.answer",
                result = "ok",
                session = %req.session_id,
                request = %req.request_id,
                option = %decision,
                "permission decision"
            );
            Ok(Json(Ack::OK))
        }
        Err(err) => {
            tracing::info!(
                target: "audit",
                op = "permission.answer",
                result = "denied",
                session = %req.session_id,
                request = %req.request_id,
                option = %decision,
                "permission decision refused"
            );
            Err(err)
        }
    }
}

/// `POST /api/v1/sessions/rename`: changes a session's title.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Internal` for storage errors.
pub async fn rename_session(
    State(state): State<AppState>,
    Json(req): Json<RenameSessionRequest>,
) -> Result<Json<Ack>, HttpError> {
    state.sessions.rename(&req.session_id, req.title).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/close`: stops the session's agent and closes it.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` while it is still starting.
pub async fn close_session(
    State(state): State<AppState>,
    Json(req): Json<SessionRef>,
) -> Result<Json<Ack>, HttpError> {
    state.sessions.close(&req.session_id).await?;
    Ok(Json(Ack::OK))
}
