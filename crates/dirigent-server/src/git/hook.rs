//! Turn hook: when a prompt turn ends inside a registered project or a watched root, the repository may have changed,
//! so its change event is published. Other sessions are ignored.

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_types::{SessionEventKind, SessionId};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::hooks::{HookCtx, SessionHook};
use crate::sessions::blocking;

/// The git hook: publishes a change event when a turn ends in a repository the server knows.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(GitHook)
}

/// Turns end here; the hook only reads the session's folder and the known repositories.
struct GitHook;

impl SessionHook for GitHook {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        _batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if ctx.turn_end.is_none() {
                return;
            }
            let store = Arc::clone(&ctx.state.store);
            let session_id = id.clone();
            let Ok(Ok(Some(session))) = tokio::task::spawn_blocking(move || store.get_session(&session_id))
                .await
                .map(|r| r.map_err(|_| ()))
            else {
                return;
            };
            let cwd = PathBuf::from(&session.cwd);
            let Ok(cwd) = tokio::task::spawn_blocking(move || std::fs::canonicalize(&cwd))
                .await
                .unwrap_or(Err(std::io::Error::other("join")))
            else {
                return;
            };
            for root in known_roots(ctx.state).await {
                if cwd.starts_with(&root) {
                    ctx.state.git.touch(&root);
                }
            }
        })
    }
}

/// Canonical roots the server knows about: registered projects and the roots of watchers.
async fn known_roots(state: &AppState) -> Vec<PathBuf> {
    let store = Arc::clone(&state.store);
    let projects = blocking(move || store.list_projects()).await.unwrap_or_default();
    let mut roots: Vec<PathBuf> = projects.into_iter().map(|p| PathBuf::from(p.path)).collect();
    roots.extend(state.git.watched_roots());
    let mut canonical = Vec::new();
    for root in roots {
        if let Ok(path) = tokio::task::spawn_blocking(move || std::fs::canonicalize(&root))
            .await
            .unwrap_or(Err(std::io::Error::other("join")))
        {
            canonical.push(path);
        }
    }
    canonical.sort();
    canonical.dedup();
    canonical
}
