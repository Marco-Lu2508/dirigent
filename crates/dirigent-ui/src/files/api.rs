//! Request builders and typed wrappers of the files routes, plus the pure reading of the 409 body of a stale save.
//! Reads (`FILES_LIST`, `FILES_OPEN`, `FILES_MARKDOWN`, `FILES_OFFICE`) and the save send `POST` with JSON. The save
//! sends the CSRF header; the GET routes of preview and download are plain URLs built in `preview.rs`.

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::{
    FilesListRequest, FilesListResponse, FilesOpenResponse, FilesPathRequest, FilesSaveRequest,
    FilesSaveResponse, MarkdownPreview, OfficePreview,
};
use dirigent_protocol::routes;
use dirigent_types::{FileVersion, LineEnding, WorkspacePath};
use gloo_net::http::Request;
use serde_json::Value;
use web_sys::RequestCredentials;

use crate::api::{CommandError, post};

/// Body of `FILES_LIST` for one directory (`""` is the root).
#[must_use]
pub fn request_list(root: &str, path: &str) -> FilesListRequest {
    FilesListRequest { root: root.to_owned(), path: path.to_owned() }
}

/// Body of the one-file routes (`FILES_OPEN`, `FILES_MARKDOWN`, `FILES_OFFICE`).
#[must_use]
pub fn request_path(root: &str, path: &WorkspacePath) -> FilesPathRequest {
    FilesPathRequest { root: root.to_owned(), path: path.clone() }
}

/// Body of `FILES_SAVE`. `overwrite` is set only after the user picked "overwrite" on a conflict.
#[must_use]
pub fn request_save(
    root: &str,
    path: &WorkspacePath,
    text: String,
    expected: FileVersion,
    line_ending: LineEnding,
    overwrite: bool,
) -> FilesSaveRequest {
    FilesSaveRequest { root: root.to_owned(), path: path.clone(), text, expected, line_ending, overwrite }
}

/// Outcome of a save as the editor sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Saved; the buffer now matches this version.
    Saved(FileVersion),
    /// The file changed on disk. `current` is the version on disk; the user chooses reload or overwrite.
    Stale { current: FileVersion },
    /// Any other failure; the message is shown.
    Failed(String),
}

/// Reads the `current` version of a 409 body. The body carries the code and the version only (ED15, D10).
/// `None` when the body has no decodable `current`.
#[must_use]
pub fn stale_version(body: &Value) -> Option<FileVersion> {
    if body.get("code").and_then(Value::as_str) != Some("conflict") {
        return None;
    }
    serde_json::from_value(body.get("current")?.clone()).ok()
}

/// Decides the outcome of a save from the HTTP status and the raw body. A 2xx body is the [`FilesSaveResponse`]. A 409
/// whose body carries a `current` version is `Stale`; any other failure is `Failed` with a fixed text (the body of
/// an error is never shown, so a path or a content fragment cannot leak into the banner).
#[must_use]
pub fn outcome_of(status: u16, body: &str) -> SaveOutcome {
    if (200..300).contains(&status) {
        return match serde_json::from_str::<FilesSaveResponse>(body) {
            Ok(response) => SaveOutcome::Saved(response.version),
            Err(_) => SaveOutcome::Failed("The save answer could not be read.".to_owned()),
        };
    }
    if status == 409 {
        let parsed = serde_json::from_str::<Value>(body).ok();
        if let Some(current) = parsed.as_ref().and_then(stale_version) {
            return SaveOutcome::Stale { current };
        }
    }
    SaveOutcome::Failed(format!("The file could not be saved (HTTP {status})."))
}

/// `FILES_LIST` for one directory.
///
/// # Errors
///
/// Returns [`CommandError`] for transport and non-2xx answers.
pub async fn list(root: &str, dir: &str) -> Result<FilesListResponse, CommandError> {
    post(routes::FILES_LIST, None, &request_list(root, dir)).await
}

/// `FILES_OPEN` of a text file.
///
/// # Errors
///
/// Returns [`CommandError`] for transport and non-2xx answers.
pub async fn open(root: &str, path: &WorkspacePath) -> Result<FilesOpenResponse, CommandError> {
    post(routes::FILES_OPEN, None, &request_path(root, path)).await
}

/// `FILES_MARKDOWN` of a Markdown file. The HTML is already sanitised by the server.
///
/// # Errors
///
/// Returns [`CommandError`] for transport and non-2xx answers.
pub async fn markdown(root: &str, path: &WorkspacePath) -> Result<MarkdownPreview, CommandError> {
    post(routes::FILES_MARKDOWN, None, &request_path(root, path)).await
}

/// `FILES_OFFICE` of an Office file.
///
/// # Errors
///
/// Returns [`CommandError`] for transport and non-2xx answers.
pub async fn office(root: &str, path: &WorkspacePath) -> Result<OfficePreview, CommandError> {
    post(routes::FILES_OFFICE, None, &request_path(root, path)).await
}

/// `FILES_SAVE` with the CSRF header. The raw body is read on failure, because the 409 of a stale version carries
/// `current`; the shared `post` helper keeps only the message and would lose it.
pub async fn save(csrf: &str, request: &FilesSaveRequest) -> SaveOutcome {
    let Ok(builder) = Request::post(routes::FILES_SAVE)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .json(request)
    else {
        return SaveOutcome::Failed("The save request could not be encoded.".to_owned());
    };
    let Ok(response) = builder.send().await else {
        return SaveOutcome::Failed("Network error while saving.".to_owned());
    };
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    outcome_of(status, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn version(sha: &str) -> FileVersion {
        FileVersion { size: 3, modified_ms: 7, sha256_hex: sha.to_owned() }
    }

    /// Save flow: the 409 body with a `current` version gives the reload/overwrite choice.
    #[test]
    fn a_409_with_a_current_version_is_stale() {
        let body = json!({ "code": "conflict", "current": version("aa") }).to_string();
        assert_eq!(outcome_of(409, &body), SaveOutcome::Stale { current: version("aa") });
    }

    #[test]
    fn a_409_without_a_version_is_a_plain_failure() {
        assert!(matches!(outcome_of(409, "{\"code\":\"conflict\"}"), SaveOutcome::Failed(_)));
        assert!(matches!(outcome_of(409, "not json"), SaveOutcome::Failed(_)));
    }

    #[test]
    fn a_saved_answer_carries_the_new_version() {
        let body = json!({ "version": version("bb") }).to_string();
        assert_eq!(outcome_of(200, &body), SaveOutcome::Saved(version("bb")));
        assert!(matches!(outcome_of(200, "{}"), SaveOutcome::Failed(_)));
    }

    /// The failure text is fixed: the server body of an error is never shown.
    #[test]
    fn a_400_is_a_failure_with_a_fixed_text() {
        let out = outcome_of(400, "{\"code\":\"bad_request\",\"message\":\"/secret/path\"}");
        assert_eq!(out, SaveOutcome::Failed("The file could not be saved (HTTP 400).".to_owned()));
    }
}
