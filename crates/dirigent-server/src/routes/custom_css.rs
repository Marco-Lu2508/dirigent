//! Custom CSS routes (P5 look, `PFL8b`, D10). `PUT` sanitises the body on the server and stores it; `GET` serves the
//! stored bytes as `text/css`. The sanitiser here is the authority: the UI copy is only a preview.

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, Path as UrlPath, State};
use axum::http::HeaderMap;
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::routing::{get, put};
use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::custom_css::sanitise;
use serde::Serialize;
use uuid::Uuid;

use crate::app::AppState;
use crate::appearance::custom_css_store::{find, save};
use crate::error::HttpError;

/// Largest custom stylesheet accepted, in bytes. Checked by the body limit before the body is read.
pub const CUSTOM_CSS_BODY_MAX: usize = 64 * 1024;

/// The answer of a successful store.
#[derive(Debug, Serialize)]
pub struct Stored {
    /// Server-generated id of the stored stylesheet.
    id: String,
}

/// The custom CSS routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::CUSTOM_CSS, put(put_custom_css).layer(DefaultBodyLimit::max(CUSTOM_CSS_BODY_MAX)))
        .route(routes::CUSTOM_CSS_ITEM, get(get_custom_css))
}

/// `PUT /api/v1/custom-css`: sanitises the body and stores it under a new id.
///
/// # Errors
///
/// `400` when the body is not UTF-8 or the sanitiser refuses it; the message names the refusal kind (for example
/// `Import`) and never echoes the CSS. `500` when the file cannot be written.
pub async fn put_custom_css(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Stored>, HttpError> {
    check_csrf(&headers, &auth)?;
    let text = std::str::from_utf8(&body)
        .map_err(|_| HttpError::new(ErrorCode::BadRequest, "custom CSS: the body must be UTF-8 text"))?;
    let css = sanitise(text)
        .map_err(|err| HttpError::new(ErrorCode::BadRequest, format!("custom CSS refused: {err:?}")))?;
    let root = state.config.data_dir.clone();
    let id = Uuid::now_v7().as_hyphenated().to_string();
    let stored_id = id.clone();
    tokio::task::spawn_blocking(move || save(&root, &stored_id, &css))
        .await
        .map_err(|_| store_failed())?
        .map_err(|_| store_failed())?;
    Ok(Json(Stored { id }))
}

/// `GET /api/v1/custom-css/{id}`: the stored stylesheet as `text/css`, never sniffed by the browser.
///
/// # Errors
///
/// `404` when the id is not a UUID or no stylesheet has it.
pub async fn get_custom_css(
    State(state): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<Response, HttpError> {
    let root = state.config.data_dir.clone();
    let text = tokio::task::spawn_blocking(move || {
        find(&root, &id).and_then(|path| std::fs::read_to_string(path).ok())
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "custom CSS not found"))?;
    let mut response = Response::new(Body::from(text));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/css; charset=utf-8"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(response)
}

/// The CSRF check of a mutating handler: the header must equal the session token, compared in constant time.
fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), HttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && crate::auth::constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::Forbidden, "missing or invalid CSRF token"))
    }
}

/// The 500 for a stylesheet that could not be written; it names no path.
fn store_failed() -> HttpError {
    HttpError::new(ErrorCode::Internal, "custom CSS cannot be stored")
}
