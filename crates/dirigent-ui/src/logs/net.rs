//! Network glue of the Logs viewer: `LOG_QUERY` (GET), `LOG_CLEAR` (DELETE with CSRF) and `LOG_DOWNLOAD` (GET, a plain
//! same-origin link). Only the request paths and the answers are handled here; the state is in `mod.rs`.

use dirigent_protocol::api::LogPage;
use dirigent_protocol::{CSRF_HEADER, routes};
use gloo_net::http::Request;
use leptos::prelude::GetUntracked;
use web_sys::RequestCredentials;

use crate::api::CommandError;
use crate::app::Ctx;

use super::filter::{Filter, query_string};

/// Loads one page of entries matching `filter`, oldest first.
///
/// # Errors
///
/// Returns the server's error, or a network error. A pattern that is not sent returns an error message.
pub async fn query(filter: &Filter, since: Option<u64>, limit: u32) -> Result<LogPage, CommandError> {
    let Some(qs) = query_string(filter, since, limit) else {
        return Err(CommandError { status: 0, message: "The text filter is not a valid regex.".to_owned() });
    };
    let url = format!("{}?{qs}", routes::LOG_QUERY);
    let response = Request::get(&url)
        .credentials(RequestCredentials::Include)
        .send()
        .await
        .map_err(|err| CommandError { status: 0, message: format!("Network error: {err}") })?;
    if !response.ok() {
        return Err(CommandError {
            status: response.status(),
            message: format!("HTTP {}", response.status()),
        });
    }
    response
        .json::<LogPage>()
        .await
        .map_err(|err| CommandError { status: 0, message: format!("Network error: {err}") })
}

/// Empties the server's log ring. The caller shows the confirmation dialog first.
///
/// # Errors
///
/// Returns the server's error (for example a wrong CSRF token), or a network error.
pub async fn clear(ctx: Ctx) -> Result<(), CommandError> {
    let token = ctx.csrf.get_untracked();
    let response = Request::delete(routes::LOG_CLEAR)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, &token)
        .send()
        .await
        .map_err(|err| CommandError { status: 0, message: format!("Network error: {err}") })?;
    if response.ok() {
        Ok(())
    } else {
        Err(CommandError { status: response.status(), message: format!("HTTP {}", response.status()) })
    }
}

/// The download link target: a same-origin GET of the NDJSON file.
#[must_use]
pub fn download_href() -> &'static str {
    routes::LOG_DOWNLOAD
}
