//! Forge routes (P4, PI11): account add, remove and token set, the read routes of issues, pulls and checks, and the merge
//! route. Every route sits behind the session guard. A token is read from the secret scope only and never leaves this
//! module. Upstream failures map to HTTP statuses in [`forge_error`].

use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header::RETRY_AFTER};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_forge::base_url::{Resolved, UrlPolicy, validate};
use dirigent_forge::client::ForgeClient;
use dirigent_forge::github::GithubForge;
use dirigent_forge::gitlab::GitlabForge;
use dirigent_forge::{Forge, ForgeError, ForgeToken};
use dirigent_protocol::api::{
    Ack, ErrorCode, ForgeAddRequest, ForgeChecksRequest, ForgeChecksResponse, ForgeIssuesResponse,
    ForgeListResponse, ForgeMergeRequest, ForgePullsResponse, ForgeRemoveRequest, ForgeRepoRequest,
    ForgeToTaskRequest, ForgeToTaskResponse, ForgeTokenSetRequest,
};
use dirigent_protocol::routes;
use dirigent_store::forge_accounts::{ForgeAccount, has_token};
use dirigent_store::{SecretError, StoreError};
use dirigent_types::{ForgeConfig, ForgeId, ForgeItemKind, ForgeKind};
use serde::{Deserialize, Serialize};

use super::pickup::{ItemRef, make_task, user_actor};
use super::state::{TOKEN_NAME, load_token, scope_of};
use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::{blocking, now_ms};

/// Largest page count a forge may be configured with (the protocol cap).
const MAX_PAGES_CAP: u32 = 50;

/// An error answer, boxed so that `Result` stays small (clippy `result_large_err`).
pub struct Failure(Box<Response>);

impl From<Response> for Failure {
    fn from(response: Response) -> Self {
        Self(Box::new(response))
    }
}

impl From<HttpError> for Failure {
    fn from(err: HttpError) -> Self {
        Self::from(err.into_response())
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        *self.0
    }
}

/// A handler answer: the success response or the error response, both ready to send.
type Reply = Result<Response, Failure>;

/// Body of `FORGE_TOKEN_SET`'s answer: whether a token is stored and its display hint. The hint is the only part of
/// the token that is ever returned.
#[derive(Debug, Serialize)]
struct TokenSetReply {
    has_token: bool,
    hint: String,
}

/// Body of `FORGE_MERGE`: the protocol request plus the explicit confirmation flag. Without `confirm: true` the
/// server refuses, so one click in a client that forgets the flag cannot merge.
#[derive(Debug, Deserialize)]
struct MergeCall {
    #[serde(flatten)]
    request: ForgeMergeRequest,
    #[serde(default)]
    confirm: bool,
}

/// Runs the call on the adapter of the client's forge kind. Gitea and Forgejo adapters are not built yet (PI6, PI7).
macro_rules! on_adapter {
    ($client:ident, $forge:ident => $call:expr) => {
        match $client.kind() {
            ForgeKind::GitHub => {
                let $forge = GithubForge::new($client);
                $call.await.map_err(forge_error)
            }
            ForgeKind::GitLab => {
                let $forge = GitlabForge::new($client);
                $call.await.map_err(forge_error)
            }
            ForgeKind::Gitea | ForgeKind::Forgejo => Err(unsupported_kind()),
        }
    };
}

/// Builds a 400 answer with a message that is safe to show.
fn bad_request(message: &str) -> Failure {
    HttpError::new(ErrorCode::BadRequest, message).into()
}

/// The answer for a forge kind without an adapter yet.
fn unsupported_kind() -> Failure {
    HttpError::new(ErrorCode::Unsupported, "this forge kind is not supported yet").into()
}

/// Maps a forge failure to its HTTP answer. An upstream 401 is an empty 401: the token is not echoed and the forge's
/// own text is never shown. Blocked and insecure addresses are 422; everything the client does not map is 502.
#[must_use]
pub fn forge_error(err: ForgeError) -> Failure {
    Failure::from(forge_response(err))
}

/// The HTTP answer of a forge failure; [`forge_error`] wraps it for the handlers.
fn forge_response(err: ForgeError) -> Response {
    match err {
        ForgeError::Unauthorized => StatusCode::UNAUTHORIZED.into_response(),
        ForgeError::NotFound => HttpError::new(ErrorCode::NotFound, "not found on the forge").into_response(),
        ForgeError::RateLimited { retry_after_secs } => {
            let mut response =
                HttpError::new(ErrorCode::RateLimited, "rate limited by the forge").into_response();
            if let Some(secs) = retry_after_secs {
                response.headers_mut().insert(RETRY_AFTER, HeaderValue::from(secs));
            }
            response
        }
        ForgeError::Forbidden => {
            HttpError::new(ErrorCode::Forbidden, "the token may not perform this action").into_response()
        }
        ForgeError::Conflict => {
            HttpError::new(ErrorCode::Conflict, "the action conflicts with the item").into_response()
        }
        ForgeError::BlockedAddress => {
            HttpError::new(ErrorCode::Unsupported, "the forge address is blocked").into_response()
        }
        ForgeError::InsecureScheme => {
            HttpError::new(ErrorCode::Unsupported, "the forge address must use https").into_response()
        }
        other => HttpError::new(ErrorCode::AgentUnavailable, other.to_string()).into_response(),
    }
}

/// The stored account with the given id, or 404.
async fn find_account(state: &AppState, id: &ForgeId) -> Result<ForgeAccount, Failure> {
    let store = state.store.clone();
    let accounts = blocking(move || store.forge_accounts().list()).await?;
    accounts
        .into_iter()
        .find(|account| account.id == *id)
        .ok_or_else(|| Failure::from(HttpError::new(ErrorCode::NotFound, "forge not found")))
}

/// The wire configuration of a stored account. The token is not part of it; `has_token` says whether one is stored.
fn config_of(account: &ForgeAccount, has_token: bool) -> ForgeConfig {
    ForgeConfig {
        id: account.id.clone(),
        kind: account.kind,
        base_url: account.base_url.clone(),
        allow_private_hosts: account.allow_private_hosts.clone(),
        allow_insecure_loopback: account.allow_insecure_loopback,
        max_pages: account.max_pages,
        has_token,
    }
}

/// The URL policy of a stored account.
fn policy_of(account: &ForgeAccount) -> UrlPolicy {
    UrlPolicy {
        allow_private_hosts: account.allow_private_hosts.clone(),
        allow_insecure_loopback: account.allow_insecure_loopback,
    }
}

/// Checks a stored base URL again (after a restart the registry is empty). The host is resolved in `spawn_blocking`.
async fn validate_stored(state: &AppState, account: &ForgeAccount) -> Result<Resolved, Failure> {
    let policy = policy_of(account);
    let input = account.base_url.clone();
    let dns = state.forge.resolver();
    let resolved = tokio::task::spawn_blocking(move || validate(&input, &policy, &*dns))
        .await
        .map_err(|_| HttpError::internal())?;
    resolved.map_err(forge_error)
}

/// Builds the client of a forge: its validated address (kept from `FORGE_ADD`, or checked again) and its token.
pub(crate) async fn open_client(state: &AppState, id: &ForgeId) -> Result<ForgeClient, Failure> {
    let account = find_account(state, id).await?;
    let (config, resolved) = if let Some(found) = state.forge.entry(id) {
        found
    } else {
        let resolved = validate_stored(state, &account).await?;
        let config = config_of(&account, false);
        state.forge.remember(config.clone(), resolved.clone());
        (config, resolved)
    };
    let secrets = state.forge.secrets()?;
    let owned = id.clone();
    let token: Option<ForgeToken> = tokio::task::spawn_blocking(move || load_token(&secrets, &owned))
        .await
        .map_err(|_| HttpError::internal())??;
    let client =
        ForgeClient::new_with_clock(config, token, resolved, state.forge.clock()).map_err(forge_error)?;
    Ok(client)
}

/// `GET FORGE_LIST`: the configured forges, each with `has_token`. No token value is read or returned.
async fn list(State(state): State<AppState>) -> Reply {
    let store = state.store.clone();
    let secrets = state.forge.secrets()?;
    let forges = tokio::task::spawn_blocking(move || -> Result<Vec<ForgeConfig>, HttpError> {
        let accounts = store.forge_accounts().list().map_err(HttpError::from)?;
        accounts
            .iter()
            .map(|account| -> Result<ForgeConfig, HttpError> {
                let stored = has_token(&secrets, &account.id).map_err(|_| HttpError::internal())?;
                Ok(config_of(account, stored))
            })
            .collect()
    })
    .await
    .map_err(|_| HttpError::internal())??;
    Ok(Json(ForgeListResponse { forges }).into_response())
}

/// `POST FORGE_ADD`: validates the base URL (scheme, no userinfo, resolved address rules) and stores the account.
/// An existing account with the same id is replaced; its token stays.
async fn add(State(state): State<AppState>, Json(body): Json<ForgeAddRequest>) -> Reply {
    let cfg = body.forge;
    if cfg.max_pages == 0 || cfg.max_pages > MAX_PAGES_CAP {
        return Err(bad_request("max_pages must be 1 to 50"));
    }
    let policy = UrlPolicy {
        allow_private_hosts: cfg.allow_private_hosts.clone(),
        allow_insecure_loopback: cfg.allow_insecure_loopback,
    };
    let input = cfg.base_url.clone();
    let dns = state.forge.resolver();
    let resolved = tokio::task::spawn_blocking(move || validate(&input, &policy, &*dns))
        .await
        .map_err(|_| HttpError::internal())?
        .map_err(forge_error)?;
    let account = ForgeAccount {
        id: cfg.id.clone(),
        kind: cfg.kind,
        base_url: resolved.url.as_str().to_owned(),
        allow_private_hosts: cfg.allow_private_hosts.clone(),
        allow_insecure_loopback: cfg.allow_insecure_loopback,
        max_pages: cfg.max_pages,
        created_at_ms: now_ms(),
    };
    let store = state.store.clone();
    let id = cfg.id.clone();
    blocking(move || {
        let accounts = store.forge_accounts();
        match accounts.remove(&id) {
            Ok(()) | Err(StoreError::NotFound(_)) => {}
            Err(err) => return Err(err),
        }
        accounts.insert(&account)
    })
    .await?;
    let poll_id = cfg.id.clone();
    state.forge.remember(cfg, resolved);
    super::poll::restart(&state, poll_id).await;
    Ok(Json(Ack { ok: true }).into_response())
}

/// `POST FORGE_REMOVE`: removes the account, its stored token and its client entry. No request goes out afterwards.
async fn remove(State(state): State<AppState>, Json(body): Json<ForgeRemoveRequest>) -> Reply {
    let id = body.id;
    find_account(&state, &id).await?;
    super::poll::stop_poll(&state, &id).await;
    let store = state.store.clone();
    let row = id.clone();
    blocking(move || store.forge_accounts().remove(&row)).await?;
    let secrets = state.forge.secrets()?;
    let scoped = id.clone();
    tokio::task::spawn_blocking(move || match secrets.delete(&scope_of(&scoped), TOKEN_NAME) {
        Ok(()) | Err(SecretError::NotFound) => Ok(()),
        Err(err) => Err(err),
    })
    .await
    .map_err(|_| HttpError::internal())?
    .map_err(|err| {
        tracing::error!(error = %err, "could not delete a forge token");
        HttpError::internal()
    })?;
    state.forge.forget(&id);
    Ok(Json(Ack { ok: true }).into_response())
}

/// `POST FORGE_TOKEN_SET`: stores the token in the secret scope and answers `has_token` and the hint. An empty token
/// removes the stored one. The body is never logged: the handler skips every argument in its tracing span.
#[tracing::instrument(skip_all)]
async fn token_set(State(state): State<AppState>, Json(body): Json<ForgeTokenSetRequest>) -> Reply {
    find_account(&state, &body.id).await?;
    let secrets = state.forge.secrets()?;
    let id = body.id.clone();
    let token = body.token;
    let reply = tokio::task::spawn_blocking(move || -> Result<TokenSetReply, SecretError> {
        let scope = scope_of(&id);
        if token.is_empty() {
            match secrets.delete(&scope, TOKEN_NAME) {
                Ok(()) | Err(SecretError::NotFound) => {}
                Err(err) => return Err(err),
            }
            return Ok(TokenSetReply { has_token: false, hint: String::new() });
        }
        let hint = ForgeToken::from(token.as_str()).hint();
        secrets.put(&scope, TOKEN_NAME, token.as_bytes())?;
        Ok(TokenSetReply { has_token: true, hint })
    })
    .await
    .map_err(|_| HttpError::internal())?
    .map_err(|err| {
        tracing::error!(error = %err, "could not store a forge token");
        HttpError::internal()
    })?;
    Ok(Json(reply).into_response())
}

/// `POST FORGE_ISSUES`: the issues of one repository.
async fn issues(State(state): State<AppState>, Json(body): Json<ForgeRepoRequest>) -> Reply {
    let client = open_client(&state, &body.forge).await?;
    let page = on_adapter!(client, forge => forge.list_issues(&body.owner, &body.repo))?;
    state.forge.watch_repo(&body.forge, &body.owner, &body.repo);
    Ok(Json(ForgeIssuesResponse { issues: page.items, truncated: page.truncated }).into_response())
}

/// `POST FORGE_PULLS`: the pull requests of one repository.
async fn pulls(State(state): State<AppState>, Json(body): Json<ForgeRepoRequest>) -> Reply {
    let client = open_client(&state, &body.forge).await?;
    let page = on_adapter!(client, forge => forge.list_pulls(&body.owner, &body.repo))?;
    state.forge.watch_repo(&body.forge, &body.owner, &body.repo);
    Ok(Json(ForgePullsResponse { pulls: page.items, truncated: page.truncated }).into_response())
}

/// `POST FORGE_CHECKS`: the check runs of a pull request's head commit.
async fn checks(State(state): State<AppState>, Json(body): Json<ForgeChecksRequest>) -> Reply {
    if body.item.kind != ForgeItemKind::Pull {
        return Err(bad_request("item kind must be pull"));
    }
    let client = open_client(&state, &body.item.forge).await?;
    let checks = on_adapter!(client, forge => forge.list_checks(&body.item))?;
    Ok(Json(ForgeChecksResponse { checks }).into_response())
}

/// `POST FORGE_MERGE`: merges one pull request. The CSRF header is checked by the guard; this handler requires the
/// explicit `confirm: true` flag as well.
async fn merge(State(state): State<AppState>, Json(call): Json<MergeCall>) -> Reply {
    if !call.confirm {
        return Err(bad_request("confirm must be true to merge"));
    }
    if call.request.item.kind != ForgeItemKind::Pull {
        return Err(bad_request("item kind must be pull"));
    }
    let client = open_client(&state, &call.request.item.forge).await?;
    let method = call.request.method;
    let outcome = on_adapter!(client, forge => forge.merge_pull(&call.request.item, method))?;
    Ok(Json(outcome).into_response())
}

/// `POST FORGE_TO_TASK`: fetches one issue or pull request and makes a draft task of it in the given project. The same
/// item twice returns the task it already has. The task then follows the MA-04 flow: nothing is approved here.
async fn to_task(State(state): State<AppState>, Json(body): Json<ForgeToTaskRequest>) -> Reply {
    let item = body.item;
    let client = open_client(&state, &item.forge).await?;
    let (url, title) = match item.kind {
        ForgeItemKind::Issue => {
            let found = on_adapter!(client, forge => forge.get_issue(&item))?;
            (found.url, found.title)
        }
        ForgeItemKind::Pull => {
            let found = on_adapter!(client, forge => forge.get_pull(&item))?;
            (found.url, found.title)
        }
    };
    let made = ItemRef {
        forge: item.forge.clone(),
        kind: item.kind,
        number: item.number,
        url,
        title,
        body: String::new(),
    };
    let task_id = make_task(&state, user_actor(), body.project_id, made).await?;
    Ok(Json(ForgeToTaskResponse { task_id }).into_response())
}

/// The forge routes. The caller puts them behind the session guard.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::FORGE_LIST, get(list))
        .route(routes::FORGE_ADD, post(add))
        .route(routes::FORGE_REMOVE, post(remove))
        .route(routes::FORGE_TOKEN_SET, post(token_set))
        .route(routes::FORGE_ISSUES, post(issues))
        .route(routes::FORGE_PULLS, post(pulls))
        .route(routes::FORGE_CHECKS, post(checks))
        .route(routes::FORGE_MERGE, post(merge))
        .route(routes::FORGE_TO_TASK, post(to_task))
}
