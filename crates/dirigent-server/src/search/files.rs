//! `SEARCH_FILES`: the fuzzy file finder over the path index of one project root.

use axum::Json;
use axum::extract::State;
use dirigent_protocol::api::{SearchFilesRequest, SearchFilesResponse};
use dirigent_search::fuzzy;
use dirigent_types::{FileMatch, WorkspacePath};

use super::{check_query, ready_index};
use crate::app::AppState;
use crate::error::HttpError;
use crate::files::blocking;
use crate::files::roots::resolve_root;

/// Most matches the finder returns, whatever `limit` asks for.
const MAX_LIMIT: u32 = 100;

/// `POST /api/v1/search/files`: the best `limit` (at most 100) paths of the index matching `query`, best first.
///
/// # Errors
///
/// 400 for an invalid project identifier or a query longer than 512 characters, 404 for an unknown project, and
/// 500 when the first index build fails.
pub async fn handle(
    State(state): State<AppState>,
    Json(req): Json<SearchFilesRequest>,
) -> Result<Json<SearchFilesResponse>, HttpError> {
    check_query(&req.query)?;
    let root = resolve_root(&state, &req.root)?;
    let index = ready_index(&state, &req.root, root).await?;
    let limit = usize::try_from(req.limit.min(MAX_LIMIT)).unwrap_or(0);
    let query = req.query;
    let matches = blocking(move || {
        let snapshot = index.snapshot();
        let paths: Vec<(&str, usize)> =
            snapshot.entries().iter().map(|e| (e.path.as_ref(), e.basename as usize)).collect();
        fuzzy::rank(&query, &paths, limit)
            .into_iter()
            .filter_map(|m| {
                let path = WorkspacePath::new(&m.path).ok()?;
                Some(FileMatch { path, score: m.score, match_ranges: m.match_ranges })
            })
            .collect::<Vec<FileMatch>>()
    })
    .await?;
    Ok(Json(SearchFilesResponse { matches }))
}
