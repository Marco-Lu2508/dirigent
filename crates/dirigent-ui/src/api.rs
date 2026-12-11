//! HTTP commands to the server. Browser glue: every call sends cookies and, for state-changing calls, the CSRF header.

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::ApiError;
use gloo_net::http::{Request, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use web_sys::RequestCredentials;
use web_sys::js_sys::Uint8Array;

/// Why a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandError {
    /// HTTP status, or `0` when no response arrived.
    pub status: u16,
    /// Text to show the user. Never contains secrets.
    pub message: String,
}

impl CommandError {
    fn transport(err: &gloo_net::Error) -> Self {
        Self { status: 0, message: format!("Network error: {err}") }
    }
}

/// Sends a `POST` with a JSON body and decodes the JSON response.
///
/// `csrf` is sent in the [`CSRF_HEADER`] header when given. Cookies are always included.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures, non-2xx responses and undecodable bodies.
pub async fn post<B, R>(path: &str, csrf: Option<&str>, body: &B) -> Result<R, CommandError>
where
    B: Serialize + ?Sized,
    R: DeserializeOwned,
{
    let response = send(path, csrf, body).await?;
    response.json::<R>().await.map_err(|err| CommandError::transport(&err))
}

/// Sends a `POST` with a JSON body and decodes the answer leniently: a 2xx answer with no body (204) or
/// with a body that is not JSON yields `None`, a JSON body yields `Some`. For routes whose success shape
/// is not worth decoding strictly (the uninstall answer differs between protocol and server).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn post_lenient<B>(
    path: &str,
    csrf: Option<&str>,
    body: &B,
) -> Result<Option<serde_json::Value>, CommandError>
where
    B: Serialize + ?Sized,
{
    let response = send(path, csrf, body).await?;
    let text = response.text().await.map_err(|err| CommandError::transport(&err))?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    Ok(serde_json::from_str(text).ok())
}

/// Sends a `POST` with a JSON body and ignores the response body.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn post_empty<B>(path: &str, csrf: Option<&str>, body: &B) -> Result<(), CommandError>
where
    B: Serialize + ?Sized,
{
    send(path, csrf, body).await.map(|_| ())
}

/// Sends a `PUT` with a JSON body and decodes the JSON response (the session-tags route replaces a set with
/// `PUT`). Cookies are always included; the CSRF header is sent when given.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures, non-2xx responses and undecodable bodies.
pub async fn put<B, R>(path: &str, csrf: Option<&str>, body: &B) -> Result<R, CommandError>
where
    B: Serialize + ?Sized,
    R: DeserializeOwned,
{
    let mut builder = Request::put(path).credentials(RequestCredentials::Include);
    if let Some(token) = csrf {
        builder = builder.header(CSRF_HEADER, token);
    }
    let request = builder.json(body).map_err(|err| CommandError::transport(&err))?;
    let response = request.send().await.map_err(|err| CommandError::transport(&err))?;
    if response.ok() {
        response.json::<R>().await.map_err(|err| CommandError::transport(&err))
    } else {
        Err(error_of(response).await)
    }
}

/// Sends a `POST` with raw bytes and the given extra headers, and decodes the JSON response. Used for uploads.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures, non-2xx responses and undecodable bodies.
#[allow(dead_code)] // Called by the CV-20 upload path; kept here so every wave 3 caller shares one helper.
pub async fn post_bytes<R>(
    path: &str,
    csrf: Option<&str>,
    headers: &[(&str, &str)],
    bytes: &[u8],
) -> Result<R, CommandError>
where
    R: DeserializeOwned,
{
    let mut builder = Request::post(path).credentials(RequestCredentials::Include);
    if let Some(token) = csrf {
        builder = builder.header(CSRF_HEADER, token);
    }
    for (name, value) in headers {
        builder = builder.header(name, value);
    }
    let request = builder.body(Uint8Array::from(bytes)).map_err(|err| CommandError::transport(&err))?;
    let response = request.send().await.map_err(|err| CommandError::transport(&err))?;
    if !response.ok() {
        let status = response.status();
        let message = match response.json::<ApiError>().await {
            Ok(error) => error.message,
            Err(_) => format!("Request failed with HTTP {status}"),
        };
        return Err(CommandError { status, message });
    }
    response.json::<R>().await.map_err(|err| CommandError::transport(&err))
}

/// Sends a `GET` with the CSRF header when given and decodes the JSON response. Used by the read-only
/// list routes (`mcp/servers`, `skills/packs`); the header is harmless on a `GET` and keeps one call shape.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures, non-2xx responses and undecodable bodies.
pub async fn get<R>(path: &str, csrf: Option<&str>) -> Result<R, CommandError>
where
    R: DeserializeOwned,
{
    let mut builder = Request::get(path).credentials(RequestCredentials::Include);
    if let Some(token) = csrf {
        builder = builder.header(CSRF_HEADER, token);
    }
    let request = builder.build().map_err(|err| CommandError::transport(&err))?;
    let response = request.send().await.map_err(|err| CommandError::transport(&err))?;
    if !response.ok() {
        return Err(error_of(response).await);
    }
    response.json::<R>().await.map_err(|err| CommandError::transport(&err))
}

/// Sends a `DELETE` with the CSRF header when given and ignores the response body (the remove routes
/// answer `204` with no body).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn del(path: &str, csrf: Option<&str>) -> Result<(), CommandError> {
    let mut builder = Request::delete(path).credentials(RequestCredentials::Include);
    if let Some(token) = csrf {
        builder = builder.header(CSRF_HEADER, token);
    }
    let request = builder.build().map_err(|err| CommandError::transport(&err))?;
    let response = request.send().await.map_err(|err| CommandError::transport(&err))?;
    if response.ok() { Ok(()) } else { Err(error_of(response).await) }
}

/// The failure of a response that already arrived: the server's message when it sent one, else the status.
async fn error_of(response: Response) -> CommandError {
    let status = response.status();
    let message = match response.json::<ApiError>().await {
        Ok(error) => error.message,
        Err(_) => format!("Request failed with HTTP {status}"),
    };
    CommandError { status, message }
}

async fn send<B>(path: &str, csrf: Option<&str>, body: &B) -> Result<Response, CommandError>
where
    B: Serialize + ?Sized,
{
    let mut builder = Request::post(path).credentials(RequestCredentials::Include);
    if let Some(token) = csrf {
        builder = builder.header(CSRF_HEADER, token);
    }
    let request = builder.json(body).map_err(|err| CommandError::transport(&err))?;
    let response = request.send().await.map_err(|err| CommandError::transport(&err))?;
    if response.ok() {
        return Ok(response);
    }
    let status = response.status();
    let message = match response.json::<ApiError>().await {
        Ok(error) => error.message,
        Err(_) => format!("Request failed with HTTP {status}"),
    };
    Err(CommandError { status, message })
}
