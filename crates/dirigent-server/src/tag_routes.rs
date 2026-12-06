//! Tag and mention routes (CX9): the tag set of a session, tag counts, sessions by tag, the mentions that point at a
//! session, and mention candidates. No route here writes a mention: the send path does, after the user picks a
//! candidate (CX12).

use axum::extract::{Path, Query, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use dirigent_protocol::api::{ErrorCode, MentionCandidates, MentionList, TagSet};
use dirigent_protocol::routes;
use dirigent_store::StoreError;
use dirigent_types::{SessionId, SessionTags, Tag, TagCounts};
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::blocking;

/// Default number of sessions a tag lookup returns.
const DEFAULT_TAG_LIMIT: usize = 50;
/// Largest number of sessions a tag lookup returns.
const MAX_TAG_LIMIT: usize = 200;
/// Shortest prefix a mention candidate search accepts, in characters.
const MIN_CANDIDATE_PREFIX: usize = 8;
/// Default number of mention candidates.
const DEFAULT_CANDIDATE_LIMIT: usize = 10;
/// Largest number of mention candidates.
const MAX_CANDIDATE_LIMIT: usize = 20;

/// Query of `sessions?tag=`.
#[derive(Debug, Deserialize)]
struct TagQuery {
    /// The tag to look up. Required; an invalid tag is 400.
    tag: Option<String>,
    /// `true` selects archived sessions; the default selects active ones.
    archived: Option<bool>,
    /// Most sessions to return, 1 to 200.
    limit: Option<usize>,
}

/// Query of `sessions/mention-candidates`.
#[derive(Debug, Deserialize)]
struct CandidateQuery {
    /// Prefix of the session id. At least 8 characters.
    q: Option<String>,
    /// Most candidates to return, 1 to 20.
    limit: Option<usize>,
    /// The session the mention would come from. It is never returned as a candidate.
    from: Option<String>,
}

/// Response of `sessions?tag=`: the matching session ids, most recently updated first.
#[derive(Debug, Serialize)]
struct SessionIds {
    /// Matching session ids.
    sessions: Vec<SessionId>,
}

/// Builds a 400 response with a message that is safe to show.
fn bad_request(message: impl Into<String>) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// Validates every tag of a request. One invalid tag fails the whole request.
fn parse_tags(raw: &[String]) -> Result<Vec<Tag>, HttpError> {
    raw.iter().map(|value| Tag::new(value.as_str()).map_err(|err| bad_request(err.to_string()))).collect()
}

/// Checks a requested limit against `1..=max`.
fn check_limit(limit: usize, max: usize) -> Result<(), HttpError> {
    if limit == 0 || limit > max {
        return Err(bad_request(format!("limit must be 1 to {max}")));
    }
    Ok(())
}

/// `PUT sessions/{id}/tags`: replaces the tag set of a session and answers the stored set.
async fn set_tags(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TagSet>,
) -> Result<Json<SessionTags>, HttpError> {
    let session = SessionId::new(id);
    let tags = parse_tags(&body.tags)?;
    let store = state.store.clone();
    let sid = session.clone();
    let stored = blocking(move || {
        store.set_tags(&sid, &tags)?;
        store.tags_of(&sid)
    })
    .await?;
    Ok(Json(SessionTags { session, tags: stored }))
}

/// `GET tags`: every tag with the number of sessions that carry it.
async fn list_tags(State(state): State<AppState>) -> Result<Json<TagCounts>, HttpError> {
    let store = state.store.clone();
    let counts = blocking(move || store.counts()).await?;
    Ok(Json(counts))
}

/// `GET sessions?tag=`: the sessions that carry a tag. The tag and the limit are checked before the query runs.
async fn sessions_by_tag(
    State(state): State<AppState>,
    Query(query): Query<TagQuery>,
) -> Result<Json<SessionIds>, HttpError> {
    let raw = query.tag.ok_or_else(|| bad_request("query parameter tag is required"))?;
    let tag = Tag::new(raw).map_err(|err| bad_request(err.to_string()))?;
    let limit = query.limit.unwrap_or(DEFAULT_TAG_LIMIT);
    check_limit(limit, MAX_TAG_LIMIT)?;
    let archived = query.archived.unwrap_or(false);
    let store = state.store.clone();
    let sessions = blocking(move || store.sessions_with_tag(&tag, archived, limit)).await?;
    Ok(Json(SessionIds { sessions }))
}

/// `GET sessions/{id}/mentions`: the mentions that point at a session, newest first.
async fn mentions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MentionList>, HttpError> {
    let sid = SessionId::new(id);
    let store = state.store.clone();
    let mut list = blocking(move || store.mentions_into(&sid)).await?;
    list.reverse();
    Ok(Json(MentionList { mentions: list }))
}

/// `GET sessions/mention-candidates?q=&limit=&from=`: sessions whose id starts with `q`, never `from` itself.
/// Only ids leave this function; no title, message or prompt is read or returned.
async fn candidates(
    State(state): State<AppState>,
    Query(query): Query<CandidateQuery>,
) -> Result<Json<MentionCandidates>, HttpError> {
    let prefix = query.q.unwrap_or_default();
    if prefix.chars().count() < MIN_CANDIDATE_PREFIX {
        return Err(bad_request(format!("q must be at least {MIN_CANDIDATE_PREFIX} characters")));
    }
    let limit = query.limit.unwrap_or(DEFAULT_CANDIDATE_LIMIT);
    check_limit(limit, MAX_CANDIDATE_LIMIT)?;
    let from = query.from.map(SessionId::new);
    let store = state.store.clone();
    let found = blocking(move || {
        let mut found = Vec::new();
        for info in store.list_sessions()? {
            if found.len() >= limit {
                break;
            }
            if from.as_ref() == Some(&info.id) {
                continue;
            }
            if info.id.as_str().starts_with(prefix.as_str()) {
                found.push(info.id);
            }
        }
        Ok::<Vec<SessionId>, StoreError>(found)
    })
    .await?;
    Ok(Json(MentionCandidates { candidates: found }))
}

/// The tag and mention routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::SESSION_TAGS, put(set_tags))
        .route(routes::TAGS_LIST, get(list_tags))
        .route(routes::SESSIONS_BY_TAG, get(sessions_by_tag))
        .route(routes::SESSION_MENTIONS, get(mentions))
        .route(routes::MENTION_CANDIDATES, get(candidates))
}
