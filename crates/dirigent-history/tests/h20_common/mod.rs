//! Helpers shared by the H20 integration tests: fixture setup, driving the index like the history service will,
//! and small constructors for synthetic sessions.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

pub mod synthetic;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use dirigent_history::sources::claude::{AGENT_ID, ClaudeCodeSource};
use dirigent_history::{
    CatalogEntry, HistoryCatalog, HistoryIndex, IndexHit, KnownStamps, ScanDiff, SearchFilter, SearchQuery,
    SessionKey, SessionMeta, SourceLocation, SourceRegistry, SourceStamp, TokenUsage,
};
use dirigent_types::{AgentId, MessageId, StopReason, Transcript, TranscriptItem};

use super::support::{self, MINIMAL, ms};

/// The fixture session without timestamps gets this modification time, so that its place in lists is fixed.
pub const MINIMAL_MODIFIED: &str = "2026-03-03T00:00:00Z";

/// Asserts that `items` is empty and shows them when it is not.
pub fn assert_none<T: std::fmt::Debug>(items: &[T]) {
    assert!(items.is_empty(), "expected nothing, found {items:?}");
}

pub fn agent() -> AgentId {
    AgentId::new(AGENT_ID)
}

/// A copy of the Claude fixtures with a registry, an empty catalog and an empty index, and the registry's first
/// diff already applied to the catalog (nothing is indexed yet).
pub struct Setup {
    pub guard: tempfile::TempDir,
    pub projects: PathBuf,
    pub registry: SourceRegistry,
    pub catalog: HistoryCatalog,
    pub index: HistoryIndex,
    pub first_diff: ScanDiff,
}

impl Setup {
    pub fn catalog_path(&self) -> PathBuf {
        self.guard.path().join("index/history.sqlite3")
    }

    pub fn index_dir(&self) -> PathBuf {
        self.guard.path().join("index/tantivy")
    }

    /// Indexes everything the catalog lists as pending.
    pub fn index_all(&self) -> usize {
        index_pending(&self.catalog, &self.index, &self.registry)
    }
}

pub fn setup() -> Setup {
    let (guard, projects) = support::claude_fixtures_copy();
    let minimal = support::session_file(&projects, MINIMAL);
    let modified = UNIX_EPOCH + Duration::from_millis(u64::try_from(ms(MINIMAL_MODIFIED)).unwrap());
    std::fs::File::options().write(true).open(&minimal).unwrap().set_modified(modified).unwrap();

    let mut registry = SourceRegistry::new();
    registry.register(Arc::new(ClaudeCodeSource::with_projects_dir(&projects))).unwrap();
    let catalog = HistoryCatalog::open(&guard.path().join("index/history.sqlite3")).unwrap();
    let index = HistoryIndex::open(&guard.path().join("index/tantivy")).unwrap();
    catalog.bind_index(index.id()).unwrap();
    let first_diff = registry.refresh(&agent(), &KnownStamps::new()).unwrap();
    catalog.apply(&agent(), &first_diff).unwrap();
    Setup { guard, projects, registry, catalog, index, first_diff }
}

/// What the history service does for pending sessions: load them, put them in the index in one batch, commit,
/// then mark them. Returns how many sessions were indexed.
pub fn index_pending(catalog: &HistoryCatalog, index: &HistoryIndex, registry: &SourceRegistry) -> usize {
    let mut total = 0;
    loop {
        let pending = catalog.pending_index(100).unwrap();
        if pending.is_empty() {
            return total;
        }
        let mut batch = index.batch().unwrap();
        let mut done = Vec::new();
        for entry in &pending {
            let loaded = registry.load(&entry.meta.key.agent_id, &entry.meta.location).unwrap();
            batch.put_session(entry, &loaded.transcript).unwrap();
            done.push((entry.meta.key.clone(), loaded.meta.stamp));
        }
        batch.commit().unwrap();
        for (key, stamp) in done {
            catalog.mark_indexed(&key, stamp).unwrap();
        }
        total += pending.len();
    }
}

/// A session summary for synthetic data; `native` is also used to derive its location.
pub fn meta(agent: &str, native: &str, updated_at_ms: i64) -> SessionMeta {
    SessionMeta {
        key: SessionKey::new(agent, native),
        title: None,
        cwd: None,
        git_branch: None,
        models: Vec::new(),
        created_at_ms: updated_at_ms - 1000,
        updated_at_ms,
        message_count: 2,
        usage: TokenUsage::default(),
        parent: None,
        location: SourceLocation::file(Path::new("/store").join(agent).join(format!("{native}.jsonl"))),
        stamp: SourceStamp { len: 100, modified_ms: updated_at_ms },
    }
}

/// A synthetic session of `agent` with a title, in the project `/p`.
pub fn titled(agent: &str, native: &str, title: &str, updated: i64) -> CatalogEntry {
    let mut session = meta(agent, native, updated);
    session.title = Some(title.into());
    entry(session, Some("/p"))
}

pub fn entry(meta: SessionMeta, project: Option<&str>) -> CatalogEntry {
    CatalogEntry { meta, project: project.map(str::to_owned), dirigent_session: None }
}

/// A transcript of prompts and replies: `[user, agent, turn ended]` for every pair.
pub fn chat(turns: &[(&str, &str)]) -> Transcript {
    let mut items = Vec::new();
    for (index, (user, agent)) in turns.iter().enumerate() {
        items.push(TranscriptItem::UserMessage {
            id: MessageId::new(format!("u{index}")),
            text: (*user).into(),
            attachments: Vec::new(),
        });
        items.push(TranscriptItem::AgentMessage {
            id: MessageId::new(format!("a{index}")),
            text: (*agent).into(),
        });
        items.push(TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn });
    }
    Transcript { items }
}

/// Puts one synthetic session into the index in a batch of its own.
pub fn put(index: &HistoryIndex, entry: &CatalogEntry, transcript: &Transcript) {
    let mut batch = index.batch().unwrap();
    batch.put_session(entry, transcript).unwrap();
    batch.commit().unwrap();
}

pub fn search(index: &HistoryIndex, text: &str) -> Vec<IndexHit> {
    index.search(&SearchQuery::new(text)).unwrap()
}

pub fn search_with(index: &HistoryIndex, text: &str, filter: SearchFilter) -> Vec<IndexHit> {
    index.search(&SearchQuery { filter, ..SearchQuery::new(text) }).unwrap()
}

/// The native session ids of `hits`, in order.
pub fn natives(hits: &[IndexHit]) -> Vec<&str> {
    hits.iter().map(|hit| hit.key.native_id.as_str()).collect()
}

pub fn claude(id: &str) -> SessionKey {
    SessionKey::new(AGENT_ID, id)
}
