//! Workspace search (P2): the fuzzy file finder, content search streams and the path index of each project root.
//!
//! Every route is POST and goes through the session guard. `root` is a registered project identifier, never a path.
//! Content matches are not returned in the response: they stream as `GlobalEvent::Search` to the session that
//! started them, through the event WebSocket.

pub mod cancel;
pub mod content;
pub mod files;
pub mod index_map;
pub mod stream;

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_files::WorkspaceRoot;
use dirigent_protocol::api::{Ack, ErrorCode, IndexStatus, SearchIndexRequest};
use dirigent_protocol::routes;
use dirigent_search::IndexHandle;
use dirigent_types::SearchOptions;

use self::cancel::StreamTable;
use self::index_map::IndexMap;
use crate::app::AppState;
use crate::error::HttpError;
use crate::files::roots::resolve_root;

/// Active content searches one session may run at once. A start beyond this gets 429.
pub const MAX_ACTIVE_PER_SESSION: usize = 4;
/// Longest query, in characters, for both finder and content search.
pub const MAX_QUERY_CHARS: usize = 512;
/// Largest `max_results` a content search may ask for.
pub const MAX_RESULTS_CAP: u32 = 100_000;
/// Largest `max_file_bytes` a content search may ask for: the same 10 MiB as the open route.
pub const MAX_FILE_BYTES_CAP: u64 = 10 * 1024 * 1024;
/// Longest wait for a build that is running before a search answers. Registration starts the first build, so a
/// search normally finds it nearly done; only a build that was never started by a registration starts here.
const INDEX_WAIT: Duration = Duration::from_secs(60);

/// Search state of the server: the content stream table and one path index per project root.
#[derive(Default)]
pub struct SearchState {
    /// Active content searches and open event streams per session.
    pub streams: Arc<StreamTable>,
    /// Path index and change watcher per project identifier, capped at `MAX_LIVE_INDEXES`.
    pub indexes: IndexMap,
}

impl SearchState {
    /// The index of project `id`, created on `root` (with its watcher) the first time it is asked for. Builds nothing.
    fn index_for(&self, id: &str, root: &WorkspaceRoot) -> IndexHandle {
        self.indexes.get_or_create(id, root)
    }
}

/// Refuses a query longer than [`MAX_QUERY_CHARS`] characters.
///
/// # Errors
///
/// 400 `BadRequest` with the message `query too long`.
pub fn check_query(query: &str) -> Result<(), HttpError> {
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(HttpError::new(ErrorCode::BadRequest, "query too long"));
    }
    Ok(())
}

/// The index of project `id`, built once if it has never been built. Waits for that first build (it is the only
/// wait), then returns. A build that fails returns `Internal`.
///
/// # Errors
///
/// `Internal` when the first build fails or takes longer than [`INDEX_WAIT`].
pub async fn ready_index(
    state: &AppState,
    id: &str,
    root: Arc<WorkspaceRoot>,
) -> Result<IndexHandle, HttpError> {
    let handle = state.search.index_for(id, &root);
    let status = handle.status();
    if status.built_at_ms == 0 && !status.building {
        let _ = handle.rebuild();
    }
    let deadline = Instant::now() + INDEX_WAIT;
    loop {
        let status = handle.status();
        if status.built_at_ms != 0 {
            return Ok(handle);
        }
        if !status.building {
            return Err(HttpError::internal());
        }
        if Instant::now() >= deadline {
            return Err(HttpError::new(ErrorCode::Internal, "index build timed out"));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Checks the bounds of content search options. Path filters are not implemented yet and are refused.
///
/// # Errors
///
/// 400 for a result or file-size bound out of range or an over-long filter; 422 `Unsupported` for non-empty
/// `include` or `exclude`.
pub fn check_options(options: &SearchOptions) -> Result<(), HttpError> {
    if options.max_results == 0 || options.max_results > MAX_RESULTS_CAP {
        return Err(HttpError::new(ErrorCode::BadRequest, "max_results out of range"));
    }
    if options.max_file_bytes == 0 || options.max_file_bytes > MAX_FILE_BYTES_CAP {
        return Err(HttpError::new(ErrorCode::BadRequest, "max_file_bytes out of range"));
    }
    if !options.include.is_empty() || !options.exclude.is_empty() {
        return Err(HttpError::new(ErrorCode::Unsupported, "path filters are not supported yet"));
    }
    Ok(())
}

/// The search routes: finder, content start and cancel, and the path index status and rebuild.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::SEARCH_FILES, post(files::handle))
        .route(routes::SEARCH_CONTENT_START, post(content::start))
        .route(routes::SEARCH_CONTENT_CANCEL, post(cancel::cancel))
        .route(routes::SEARCH_INDEX_STATUS, post(index_status))
        .route(routes::SEARCH_INDEX_REBUILD, post(index_rebuild))
}

/// `POST /api/v1/search/index/status`: counts and build state of the index. Does not start a build.
async fn index_status(
    State(state): State<AppState>,
    Json(req): Json<SearchIndexRequest>,
) -> Result<Json<IndexStatus>, HttpError> {
    let root = resolve_root(&state, &req.root)?;
    let status = state.search.index_for(&req.root, &root).status();
    Ok(Json(IndexStatus {
        files: status.files,
        building: status.building,
        built_at_ms: (status.built_at_ms != 0).then(|| i64::try_from(status.built_at_ms).unwrap_or(i64::MAX)),
    }))
}

/// `POST /api/v1/search/index/rebuild`: starts a rebuild unless one runs. `Ack` either way.
async fn index_rebuild(
    State(state): State<AppState>,
    Json(req): Json<SearchIndexRequest>,
) -> Result<Json<Ack>, HttpError> {
    let root = resolve_root(&state, &req.root)?;
    let _started = state.search.index_for(&req.root, &root).rebuild();
    Ok(Json(Ack { ok: true }))
}
