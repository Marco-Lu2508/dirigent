//! Conversions from the history crate's records to the wire types.

use dirigent_history::index::Snippet;
use dirigent_history::{CatalogEntry, SessionMeta};
use dirigent_types::{HistorySession, HistorySnippet, SessionId};

/// The wire form of a catalog entry. `resumable` is true for a top-level session with a working directory, which
/// `HISTORY_OPEN` can continue through the agent's resume.
#[must_use]
pub(super) fn session(entry: &CatalogEntry) -> HistorySession {
    let mut out = meta_session(&entry.meta);
    out.project.clone_from(&entry.project);
    out.dirigent_session = entry.dirigent_session.as_deref().map(SessionId::new);
    out.resumable = entry.meta.parent.is_none() && entry.meta.cwd.is_some();
    out
}

/// The wire form of a bare meta (a transcript read from the agent's store has no catalog record at hand).
#[must_use]
pub(super) fn meta_session(meta: &SessionMeta) -> HistorySession {
    let project = meta
        .cwd
        .as_deref()
        .map(|cwd| dirigent_history::project_root(std::path::Path::new(cwd)).to_string_lossy().into_owned());
    HistorySession {
        key: meta.key.to_string(),
        agent_id: meta.key.agent_id.clone(),
        native_id: meta.key.native_id.clone(),
        title: meta.title.clone(),
        cwd: meta.cwd.clone(),
        project,
        git_branch: meta.git_branch.clone(),
        models: meta.models.clone(),
        created_at_ms: meta.created_at_ms,
        updated_at_ms: meta.updated_at_ms,
        message_count: meta.message_count,
        usage: meta.usage,
        parent_key: meta.parent.as_ref().map(ToString::to_string),
        dirigent_session: None,
        resumable: false,
    }
}

/// The wire form of a snippet: byte ranges that do not fit in 32 bits are dropped.
#[must_use]
pub(super) fn snippet(snippet: &Snippet) -> HistorySnippet {
    let highlights = snippet
        .highlights
        .iter()
        .filter_map(|range| Some([u32::try_from(range.start).ok()?, u32::try_from(range.end).ok()?]))
        .collect();
    HistorySnippet { text: snippet.text.clone(), highlights }
}
