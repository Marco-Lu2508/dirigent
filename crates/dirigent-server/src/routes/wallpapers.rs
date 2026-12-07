//! Wallpaper routes (P5 look, PFL8): `POST /api/v1/wallpapers` stores an upload and answers its id; `GET` serves the
//! stored bytes with the type of the stored format. The client never names a path; the id is a server-made UUID.

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use dirigent_protocol::routes;
use serde::Serialize;

use crate::app::AppState;
use crate::appearance::wallpaper_store::{Accepted, WALLPAPER_MAX_BYTES, WallpaperError, accept, find, save};

/// Path of one stored wallpaper. The `GET` route is not in `dirigent_protocol::routes`, so it is named here.
const WALLPAPER_GET: &str = "/api/v1/wallpapers/{id}";

/// The answer of a successful upload.
#[derive(Debug, Serialize)]
struct Uploaded {
    /// Server-generated id of the stored wallpaper.
    id: String,
}

/// Why an upload failed inside the blocking pool.
enum Failure {
    /// A check of the wallpaper refused it.
    Refused(WallpaperError),
    /// The file could not be written.
    Store,
}

/// The wallpaper routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::WALLPAPERS, post(upload).layer(DefaultBodyLimit::max(WALLPAPER_MAX_BYTES)))
        .route(WALLPAPER_GET, get(get_wallpaper))
}

/// `POST /api/v1/wallpapers`: checks, re-encodes and stores the raw body. The declared type is ignored.
///
/// # Errors
///
/// `413` for a file over 8 MB or over 40 megapixels, `415` for a type other than PNG, JPEG or WebP, `400` for an image
/// that does not decode, `500` when the file cannot be written. Each refusal is a plain-text sentence, nothing else.
pub async fn upload(State(state): State<AppState>, body: Bytes) -> Response {
    let root = state.config.data_dir.clone();
    let stored = tokio::task::spawn_blocking(move || -> Result<String, Failure> {
        let accepted: Accepted = accept(&body).map_err(Failure::Refused)?;
        let id = uuid::Uuid::now_v7().as_hyphenated().to_string();
        save(&root, &id, &accepted).map_err(|_| Failure::Store)?;
        Ok(id)
    })
    .await;
    match stored {
        Ok(Ok(id)) => Json(Uploaded { id }).into_response(),
        Ok(Err(Failure::Refused(err))) => refusal(err),
        Ok(Err(Failure::Store)) | Err(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, "the wallpaper cannot be stored").into_response()
        }
    }
}

/// The status and sentence of a refused upload.
fn refusal(err: WallpaperError) -> Response {
    let (status, message) = match err {
        WallpaperError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "the wallpaper is larger than 8 MB"),
        WallpaperError::TooManyPixels => {
            (StatusCode::PAYLOAD_TOO_LARGE, "the wallpaper has more than 40 megapixels")
        }
        WallpaperError::UnsupportedType => {
            (StatusCode::UNSUPPORTED_MEDIA_TYPE, "a wallpaper must be a PNG, JPEG or WebP image")
        }
        WallpaperError::Corrupt => (StatusCode::BAD_REQUEST, "the wallpaper does not decode"),
    };
    (status, message).into_response()
}

/// `GET /api/v1/wallpapers/{id}`: the stored bytes, typed by the stored format, never sniffed by the browser.
///
/// # Errors
///
/// `404` when the id is not a UUID or no wallpaper has it.
pub async fn get_wallpaper(State(state): State<AppState>, UrlPath(id): UrlPath<String>) -> Response {
    let root = state.config.data_dir.clone();
    let found = tokio::task::spawn_blocking(move || {
        let (path, format) = find(&root, &id)?;
        let data = std::fs::read(path).ok()?;
        Some((data, format))
    })
    .await;
    let Ok(Some((data, format))) = found else {
        return (StatusCode::NOT_FOUND, "wallpaper not found").into_response();
    };
    let mut response = Response::new(Body::from(data));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(format.mime()));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    response
}
