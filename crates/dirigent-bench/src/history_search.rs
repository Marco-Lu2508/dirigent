//! The history search benchmark (`history_search_p95_ms`): a synthetic corpus of agent sessions, indexed through
//! [`HistoryIndex`] and searched through [`HistoryService::search`], the path the server uses.
//!
//! Everything is generated from fixed seeds into a temporary directory that is deleted afterwards. Index time is
//! reported, not budgeted. Timings are only meaningful on an idle machine; a run on a loaded machine must say so.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "synthetic sizes are far below every limit of these casts"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context;
use dirigent_history::index::{HistoryIndex, SearchFilter, SearchQuery};
use dirigent_history::{
    CatalogEntry, HistoryCatalog, HistoryConfig, HistoryService, ScanDiff, SessionKey, SessionMeta,
    SourceLocation, SourceRegistry, SourceStamp, TokenUsage,
};
use dirigent_types::{AgentId, MessageId, Transcript, TranscriptItem};

use crate::stats;

/// Sessions in a full run.
pub const DEFAULT_SESSIONS: usize = 100_000;
/// Sessions in the smoke test.
pub const SMOKE_SESSIONS: usize = 1_000;
/// Searches per run: a fixed list, the same in every run.
pub const QUERIES: usize = 200;
/// Turns per session.
const TURNS: usize = 10;
/// Words in the synthetic vocabulary, with Zipf frequencies.
const VOCAB: usize = 20_000;
const AGENTS: usize = 5;
const PROJECTS: usize = 40;
/// Sessions per index batch; the batch's commit is part of the timed index time.
const COMMIT_EVERY: usize = 1_000;
const CORPUS_SEED: u64 = 0x5EED_0024;
const QUERY_SEED: u64 = 0x0024_5EED;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
/// 2025-06-01T00:00:00Z.
const BASE_MS: i64 = 1_748_736_000_000;
/// Session times span eighteen months.
const SPAN_DAYS: u64 = 548;

/// A splitmix64 generator: the same sequence for the same seed on every platform.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`; `n` must be positive.
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Cumulative Zipf weights of the vocabulary: the word of rank `r` has weight `1 / (r + 1)`.
fn zipf_cdf() -> Vec<f64> {
    let mut total = 0.0;
    (0..VOCAB)
        .map(|rank| {
            total += 1.0 / (rank + 1) as f64;
            total
        })
        .collect()
}

/// Draws a word rank with Zipf frequencies.
fn zipf_rank(cdf: &[f64], rng: &mut Rng) -> usize {
    let target = rng.unit() * cdf[cdf.len() - 1];
    cdf.partition_point(|&c| c < target).min(cdf.len() - 1)
}

/// The word of a vocabulary rank. Five digits, so a prefix query of five characters is never ambiguous.
fn word(rank: usize) -> String {
    format!("w{rank:05}")
}

/// `count` Zipf-drawn words separated by spaces.
fn text(cdf: &[f64], rng: &mut Rng, count: usize) -> String {
    (0..count).map(|_| word(zipf_rank(cdf, rng))).collect::<Vec<_>>().join(" ")
}

/// A session of [`TURNS`] turns; each turn is a prompt and a reply that together hold 150 to 400 words.
fn transcript(cdf: &[f64], rng: &mut Rng, index: usize) -> Transcript {
    let mut transcript = Transcript::new();
    for turn in 0..TURNS {
        let words = 150 + rng.below(251) as usize;
        let prompt = words / 2;
        transcript.items.push(TranscriptItem::UserMessage {
            id: MessageId::new(format!("u{index}-{turn}")),
            text: text(cdf, rng, prompt),
            attachments: Vec::new(),
        });
        transcript.items.push(TranscriptItem::AgentMessage {
            id: MessageId::new(format!("a{index}-{turn}")),
            text: text(cdf, rng, words - prompt),
        });
    }
    transcript
}

/// The catalog record of session `index`: five agents, forty projects, times spread over the eighteen months.
fn entry(index: usize, rng: &mut Rng) -> CatalogEntry {
    let agent = AgentId::new(format!("agent-{}", index % AGENTS));
    let project = format!("/home/dev/project-{:02}", index % PROJECTS);
    let created = BASE_MS + rng.below(SPAN_DAYS * DAY_MS as u64) as i64;
    let updated = created + HOUR_MS;
    let meta = SessionMeta {
        key: SessionKey::new(agent, format!("native-{index}")),
        title: Some(format!("session {index}")),
        cwd: Some(project.clone()),
        git_branch: None,
        models: vec!["model-x".to_owned()],
        created_at_ms: created,
        updated_at_ms: updated,
        message_count: (2 * TURNS) as u32,
        usage: TokenUsage::default(),
        parent: None,
        location: SourceLocation::file(format!("/synthetic/{index}.jsonl")),
        stamp: SourceStamp { len: index as u64 + 1, modified_ms: updated },
    };
    CatalogEntry { meta, project: Some(project), dirigent_session: None }
}

/// Indexes `sessions` synthetic sessions into `root` (`tantivy/` and `history.sqlite3`, as the service expects) and
/// marks them indexed in the catalog. Returns the time spent in the index batches.
fn build(root: &Path, cdf: &[f64], rng: &mut Rng, sessions: usize) -> anyhow::Result<Duration> {
    let index = HistoryIndex::open(&root.join("tantivy"))?;
    let mut entries = Vec::with_capacity(sessions);
    let mut index_time = Duration::ZERO;
    for start in (0..sessions).step_by(COMMIT_EVERY) {
        // Generation is not timed; only the batch that indexes the chunk is.
        let chunk: Vec<(CatalogEntry, Transcript)> = (start..(start + COMMIT_EVERY).min(sessions))
            .map(|i| (entry(i, rng), transcript(cdf, rng, i)))
            .collect();
        let began = Instant::now();
        let mut batch = index.batch()?;
        for (entry, transcript) in &chunk {
            batch.put_session(entry, transcript)?;
        }
        batch.commit()?;
        index_time += began.elapsed();
        entries.extend(chunk.into_iter().map(|(entry, _)| entry));
    }
    let id = index.id().to_owned();
    drop(index);
    let catalog = HistoryCatalog::open(&root.join("history.sqlite3"))?;
    catalog.bind_index(&id)?;
    for agent in 0..AGENTS {
        let agent_id = AgentId::new(format!("agent-{agent}"));
        let changed: Vec<SessionMeta> =
            entries.iter().filter(|e| e.meta.key.agent_id == agent_id).map(|e| e.meta.clone()).collect();
        catalog.apply(&agent_id, &ScanDiff { changed, ..ScanDiff::default() })?;
    }
    let marks: Vec<(SessionKey, SourceStamp)> =
        entries.iter().map(|e| (e.meta.key.clone(), e.meta.stamp)).collect();
    catalog.mark_indexed_batch(&marks)?;
    Ok(index_time)
}

/// The fixed query list: one to three words drawn from the top, middle and tail of the vocabulary, as single words,
/// pairs, phrases and prefixes. Queries with `q % 4 == 1` carry an agent filter, `q % 4 == 3` a date filter.
fn queries() -> Vec<SearchQuery> {
    let mut rng = Rng(QUERY_SEED);
    (0..QUERIES)
        .map(|q| {
            let a = word(band(&mut rng));
            let b = word(band(&mut rng));
            let text = match q % 4 {
                0 => a.clone(),
                1 => format!("{a} {b}"),
                2 => format!("\"{a} {b}\""),
                _ => format!("{}*", &a[..5]),
            };
            let mut query = SearchQuery::new(text);
            match q % 4 {
                1 => {
                    let agent = AgentId::new(format!("agent-{}", q % AGENTS));
                    query.filter = SearchFilter { agents: vec![agent], ..SearchFilter::default() };
                }
                3 => {
                    let from = BASE_MS + 180 * DAY_MS;
                    let to = BASE_MS + 400 * DAY_MS;
                    query.filter = SearchFilter {
                        updated_from_ms: Some(from),
                        updated_to_ms: Some(to),
                        ..SearchFilter::default()
                    };
                }
                _ => {}
            }
            query
        })
        .collect()
}

/// A vocabulary rank from the top 100, the middle band or the tail, one third each.
fn band(rng: &mut Rng) -> usize {
    match rng.below(3) {
        0 => rng.below(100) as usize,
        1 => 100 + rng.below(1_900) as usize,
        _ => 2_000 + rng.below(18_000) as usize,
    }
}

/// Runs every fixed query through a [`HistoryService`] on `root`. Returns the latencies in milliseconds and the mean
/// number of sessions a query returned (zero would mean the timings measure nothing).
fn search_all(root: &Path) -> anyhow::Result<(Vec<f64>, f64)> {
    let service = HistoryService::start(HistoryConfig::new(root), SourceRegistry::new())?;
    let mut latencies = Vec::with_capacity(QUERIES);
    let mut hits = 0usize;
    for query in queries() {
        let began = Instant::now();
        let found = service.search(&query)?;
        latencies.push(began.elapsed().as_secs_f64() * 1_000.0);
        hits += found.len();
    }
    Ok((latencies, hits as f64 / QUERIES as f64))
}

/// Generates, indexes and searches `sessions` sessions in a temporary directory that is deleted on return.
/// Returns `history_index_ms`, `history_search_p50_ms`, `history_search_p95_ms`, `history_search_p99_ms` and
/// `history_search_hits_mean`.
pub fn run(sessions: usize) -> anyhow::Result<BTreeMap<String, f64>> {
    let dir = tempfile::tempdir().context("cannot create the history benchmark directory")?;
    let cdf = zipf_cdf();
    let mut rng = Rng(CORPUS_SEED);
    let index_time = build(dir.path(), &cdf, &mut rng, sessions)?;
    let (mut latencies, mean_hits) = search_all(dir.path())?;
    let mut metrics = BTreeMap::new();
    metrics.insert("history_index_ms".to_owned(), index_time.as_secs_f64() * 1_000.0);
    metrics.insert("history_search_hits_mean".to_owned(), mean_hits);
    for (name, p) in
        [("history_search_p50_ms", 50.0), ("history_search_p95_ms", 95.0), ("history_search_p99_ms", 99.0)]
    {
        metrics.insert(name.to_owned(), stats::percentile(&mut latencies, p).unwrap_or(f64::NAN));
    }
    Ok(metrics)
}
