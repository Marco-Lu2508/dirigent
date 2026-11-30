//! Helpers of the H21 service tests: a source wrapper that counts and fails on request, a slow generated
//! source, and bounded waits with readable failures.
#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_possible_wrap,
    clippy::unused_self
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dirigent_history::sources::claude::{AGENT_ID, ClaudeCodeSource};
use dirigent_history::{
    HistoryConfig, HistoryError, HistoryService, HistorySource, LoadedSession, ScanEntry, SearchQuery,
    SessionKey, SessionMeta, SourceLocation, SourceRegistry, SourceStamp, TokenUsage,
};
use dirigent_types::{AgentId, MessageId, StopReason, Transcript, TranscriptItem};

/// The longest any test waits for something that should take milliseconds; generous for loaded machines.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// The Claude source over a fixture copy, counting its reads and failing on request.
pub struct Probe {
    inner: ClaudeCodeSource,
    pub read_metas: AtomicUsize,
    pub loads: AtomicUsize,
    pub fail_meta_of: Mutex<Option<PathBuf>>,
}

impl Probe {
    pub fn new(projects: &Path) -> Arc<Self> {
        Arc::new(Self {
            inner: ClaudeCodeSource::with_projects_dir(projects),
            read_metas: AtomicUsize::new(0),
            loads: AtomicUsize::new(0),
            fail_meta_of: Mutex::new(None),
        })
    }

    pub fn reads(&self) -> (usize, usize) {
        (self.read_metas.load(Ordering::SeqCst), self.loads.load(Ordering::SeqCst))
    }
}

impl HistorySource for Probe {
    fn agent_id(&self) -> &AgentId {
        self.inner.agent_id()
    }
    fn watch_roots(&self) -> Vec<PathBuf> {
        self.inner.watch_roots()
    }
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        self.inner.scan()
    }
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        self.inner.locate(changed)
    }
    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        self.read_metas.fetch_add(1, Ordering::SeqCst);
        if self.fail_meta_of.lock().unwrap().as_deref() == Some(entry.location.path.as_path()) {
            return Err(HistoryError::Unsupported {
                path: entry.location.path.clone(),
                message: "injected".into(),
            });
        }
        self.inner.read_meta(entry)
    }
    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.inner.load(location)
    }
}

/// A registry with the probe as the Claude source.
pub fn registry(probe: &Arc<Probe>) -> SourceRegistry {
    let mut registry = SourceRegistry::new();
    registry.register(Arc::clone(probe) as Arc<dyn HistorySource>).unwrap();
    registry
}

/// Short intervals for tests; the data lives in `data`.
pub fn config(data: &Path) -> HistoryConfig {
    let mut config = HistoryConfig::new(data.join("index"));
    config.debounce = Duration::from_millis(50);
    config.poll_every = Duration::from_millis(100);
    config.commit_interval = Duration::from_millis(50);
    config.notify_interval = Duration::from_millis(100);
    config
}

pub fn claude() -> AgentId {
    AgentId::new(AGENT_ID)
}

/// Registers a change callback that forwards every revision into a channel.
pub fn revisions(service: &HistoryService) -> Receiver<u64> {
    let (tx, rx) = channel();
    service.on_change(Box::new(move |revision| {
        let _ = tx.send(revision);
    }));
    rx
}

/// Waits (on the revision channel, no sleeping) until `condition` holds, checking it once up front and after
/// every announced change. Returns the last revision seen. Panics with `what` when it never holds.
pub fn eventually(rx: &Receiver<u64>, what: &str, mut condition: impl FnMut() -> bool) -> u64 {
    let deadline = Instant::now() + PATIENCE;
    let mut last = 0;
    loop {
        if condition() {
            return last;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(revision) => last = revision,
            Err(error) => panic!("{error}: waited {PATIENCE:?} for: {what}"),
        }
    }
}

/// The native ids of the sessions a search finds.
pub fn found(service: &HistoryService, text: &str) -> Vec<String> {
    let results = service.search(&SearchQuery::new(text)).unwrap();
    results.into_iter().map(|result| result.entry.meta.key.native_id).collect()
}

/// The native ids of every listed session.
pub fn listed(service: &HistoryService) -> Vec<String> {
    let page = service.list(&dirigent_history::SearchFilter::default(), None, 500).unwrap();
    page.entries.into_iter().map(|entry| entry.meta.key.native_id).collect()
}

/// Appends a line to a file.
pub fn append(path: &Path, line: &str) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(file, "{line}").unwrap();
}

/// A Claude user record of the basic fixture session.
pub fn user_record(session: &str, uuid: &str, text: &str) -> String {
    format!(
        "{{\"parentUuid\":\"a-6\",\"sessionId\":\"{session}\",\"cwd\":\"/home/dev/demo\",\"gitBranch\":\"main\",\
         \"version\":\"2.1.0\",\"userType\":\"external\",\"isSidechain\":false,\"type\":\"user\",\"uuid\":\"{uuid}\",\
         \"timestamp\":\"2026-03-01T10:05:00.000Z\",\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}"
    )
}

/// A generated store of `count` sessions whose `load` takes a while, for tests of stopping mid-index.
pub struct SlowSource {
    agent: AgentId,
    count: usize,
    pub loads: AtomicUsize,
    first_load: Mutex<Option<Sender<()>>>,
}

impl SlowSource {
    pub fn new(count: usize) -> (Arc<Self>, Receiver<()>) {
        let (tx, rx) = channel();
        let source = Self {
            agent: AgentId::new("slow"),
            count,
            loads: AtomicUsize::new(0),
            first_load: Mutex::new(Some(tx)),
        };
        (Arc::new(source), rx)
    }

    fn location(index: usize) -> SourceLocation {
        SourceLocation::file(format!("/slow-store/session-{index}.jsonl"))
    }

    fn index_of(location: &SourceLocation) -> Option<usize> {
        let stem = location.path.file_stem()?.to_str()?;
        stem.strip_prefix("session-")?.parse().ok()
    }

    fn stamp(index: usize) -> SourceStamp {
        SourceStamp { len: 100 + index as u64, modified_ms: 1_000_000 + index as i64 }
    }

    fn meta(&self, index: usize) -> SessionMeta {
        SessionMeta {
            key: SessionKey::new("slow", format!("s{index}")),
            title: Some(format!("Generated session {index}")),
            cwd: None,
            git_branch: None,
            models: Vec::new(),
            created_at_ms: 1_000_000,
            updated_at_ms: 1_000_000 + index as i64,
            message_count: 2,
            usage: TokenUsage::default(),
            parent: None,
            location: Self::location(index),
            stamp: Self::stamp(index),
        }
    }
}

impl HistorySource for SlowSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent
    }
    fn watch_roots(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        Ok((0..self.count)
            .map(|index| ScanEntry { location: Self::location(index), stamp: Self::stamp(index) })
            .collect())
    }
    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        Ok(Self::index_of(&entry.location).map(|index| self.meta(index)))
    }
    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = self.first_load.lock().unwrap().take() {
            let _ = tx.send(());
        }
        // The work being simulated: reading a transcript takes time.
        std::thread::sleep(Duration::from_millis(10));
        let index = Self::index_of(location).ok_or_else(|| HistoryError::NotFound("slow".into()))?;
        let transcript = Transcript {
            items: vec![
                TranscriptItem::UserMessage {
                    id: MessageId::new("u"),
                    text: "generated words".into(),
                    attachments: Vec::new(),
                },
                TranscriptItem::AgentMessage { id: MessageId::new("a"), text: "generated reply".into() },
                TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
            ],
        };
        Ok(LoadedSession { meta: self.meta(index), transcript, skipped_lines: 0 })
    }
}
