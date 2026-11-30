//! The search benchmark of task H20: builds a catalog and a full-text index of synthetic sessions (100,000 by
//! default: ten turns of 150 to 400 words each, five agents, 40 projects, 18 months), then times the query types
//! of docs/plans/P1-history.md section 2.6 and prints p50/p95/p99 per type.
//!
//! Ignored by default because it takes minutes and about 2 GB of disk (deleted at the end):
//! `cargo test --release -p dirigent-history --test h20_bench -- --ignored --nocapture`.
//! `DIRIGENT_H20_BENCH_SESSIONS` changes the corpus size (a smoke run: 3000).
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

mod h20_common;
mod support;

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use dirigent_history::{HistoryCatalog, HistoryIndex, ScanDiff, SearchFilter, SearchQuery, SessionKey};
use dirigent_types::AgentId;
use h20_common::assert_none;
use h20_common::synthetic::{AGENTS, BASE_MS, Corpus, Rng, SPAN_MS};

const BATCH: usize = 500;

/// Timings in milliseconds per query category.
type Samples = HashMap<&'static str, Vec<f64>>;

/// One timed query with the category it belongs to.
struct Case {
    category: &'static str,
    query: SearchQuery,
}

fn dir_size(dir: &Path) -> (u64, usize) {
    let (mut bytes, mut segments) = (0, 0);
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        bytes += entry.metadata().map_or(0, |meta| meta.len());
        segments += usize::from(entry.path().extension().is_some_and(|ext| ext == "idx"));
    }
    (bytes, segments)
}

/// Size of the catalog's main file plus its write-ahead log.
fn catalog_bytes(path: &Path) -> u64 {
    ["", "-wal"]
        .iter()
        .map(|suffix| std::fs::metadata(format!("{}{suffix}", path.display())).map_or(0, |meta| meta.len()))
        .sum()
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The value at `quantile` (0 to 1) of an ascending list.
fn quantile(sorted: &[f64], quantile: f64) -> f64 {
    sorted[((sorted.len() as f64 - 1.0) * quantile).round() as usize]
}

fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "unknown".into(), |text| text.trim().to_owned())
}

/// A word of rank 1 to `size`, log-uniformly: rare and frequent words alike.
fn some_rank(rng: &mut Rng, size: usize) -> usize {
    (((size as f64).powf(rng.unit())) as usize).clamp(1, size) - 1
}

fn cases(corpus: &Corpus, per_category: usize) -> Vec<Case> {
    let vocabulary = &corpus.vocabulary;
    let mut rng = Rng::new(42);
    let mut cases = Vec::new();
    let words = |rng: &mut Rng, count: usize| -> String {
        (0..count)
            .map(|_| vocabulary.word(some_rank(rng, vocabulary.len())).to_owned())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let agent_filter = |rng: &mut Rng| SearchFilter {
        agents: vec![AgentId::new(AGENTS[rng.below(5) as usize])],
        ..SearchFilter::default()
    };
    let date_filter = |rng: &mut Rng| {
        let from = BASE_MS + rng.below((SPAN_MS - SPAN_MS / 6) as u64) as i64;
        SearchFilter {
            updated_from_ms: Some(from),
            updated_to_ms: Some(from + SPAN_MS / 6),
            ..SearchFilter::default()
        }
    };
    let mut add = |category: &'static str, text: String, filter: SearchFilter| {
        cases.push(Case { category, query: SearchQuery { filter, ..SearchQuery::new(text) } });
    };
    for _ in 0..per_category {
        add("1 word", words(&mut rng, 1), SearchFilter::default());
        add("2 words", words(&mut rng, 2), SearchFilter::default());
        add("3 words", words(&mut rng, 3), SearchFilter::default());
        let filter = agent_filter(&mut rng);
        add("1 word + agent", words(&mut rng, 1), filter);
        let filter = date_filter(&mut rng);
        add("2 words + dates", words(&mut rng, 2), filter);
        let (agent, dates) = (agent_filter(&mut rng), date_filter(&mut rng));
        let filter = SearchFilter { agents: agent.agents, ..dates };
        add("3 words + agent + dates", words(&mut rng, 3), filter);
        let word = vocabulary.word(some_rank(&mut rng, vocabulary.len() / 2)).to_owned();
        add(
            "prefix (3-4 letters)",
            format!("{}*", &word[..3 + (rng.below(2) as usize)]),
            SearchFilter::default(),
        );
        let session = corpus.session(rng.below(100) as usize);
        let text = session.transcript.items.iter().find_map(|item| match item {
            dirigent_types::TranscriptItem::AgentMessage { text, .. } => Some(text.clone()),
            _ => None,
        });
        let phrase: Vec<&str> = text.as_deref().unwrap_or("a b c").split(' ').skip(5).take(3).collect();
        add("phrase (from a text)", format!("\"{}\"", phrase.join(" ")), SearchFilter::default());
    }
    // The case the probe of section 2.6 singles out: a phrase of the two most frequent words.
    for _ in 0..per_category.min(10) {
        add(
            "phrase (2 most frequent)",
            format!("\"{} {}\"", vocabulary.word(0), vocabulary.word(1)),
            SearchFilter::default(),
        );
    }
    cases
}

fn report(title: &str, samples: &HashMap<&'static str, Vec<f64>>) {
    println!(
        "\n{title}\n{:<28} {:>5} {:>9} {:>9} {:>9} {:>9}",
        "query type", "n", "p50 ms", "p95 ms", "p99 ms", "max ms"
    );
    let mut names: Vec<_> = samples.keys().copied().collect();
    names.sort_unstable();
    for name in names.iter().copied().chain(["ALL (mixed)"]) {
        let mut all: Vec<f64> = if name == "ALL (mixed)" {
            samples.values().flatten().copied().collect()
        } else {
            samples[name].clone()
        };
        all.sort_by(f64::total_cmp);
        println!(
            "{name:<28} {:>5} {:>9.2} {:>9.2} {:>9.2} {:>9.2}",
            all.len(),
            quantile(&all, 0.5),
            quantile(&all, 0.95),
            quantile(&all, 0.99),
            all[all.len() - 1]
        );
    }
}

/// Times `cases` once each and returns the samples per category: the search alone and the search with the catalog
/// join (the hits' sessions looked up by key, as the service does to show titles and projects).
fn run_pass(
    index: &HistoryIndex,
    catalog: &HistoryCatalog,
    cases: &[Case],
    hits_seen: &mut HashMap<&'static str, (usize, usize)>,
) -> (Samples, Samples) {
    let (mut searching, mut end_to_end): (Samples, Samples) = (HashMap::new(), HashMap::new());
    for case in cases {
        let started = Instant::now();
        let hits = index.search(&case.query).unwrap();
        let searched = started.elapsed();
        let keys: Vec<SessionKey> = hits.iter().map(|hit| hit.key.clone()).collect();
        let joined = catalog.get_many(&keys).unwrap();
        let total = started.elapsed();
        assert_eq!(joined.len(), hits.len(), "every hit is in the catalog");
        searching.entry(case.category).or_default().push(ms(searched));
        end_to_end.entry(case.category).or_default().push(ms(total));
        let seen = hits_seen.entry(case.category).or_default();
        seen.0 += hits.len();
        seen.1 += 1;
    }
    (searching, end_to_end)
}

fn merge(into: &mut HashMap<&'static str, Vec<f64>>, from: HashMap<&'static str, Vec<f64>>) {
    for (category, mut samples) in from {
        into.entry(category).or_default().append(&mut samples);
    }
}

#[test]
#[ignore = "builds a large index (100,000 sessions by default); run with --release -- --ignored --nocapture"]
fn h20_bench_search_over_100k_sessions() {
    let sessions: usize = std::env::var("DIRIGENT_H20_BENCH_SESSIONS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(100_000);
    let corpus = Corpus::new(20_000, 10, 150..=400);
    let dir = tempfile::tempdir().unwrap();
    let (catalog_path, index_dir) =
        (dir.path().join("index/history.sqlite3"), dir.path().join("index/tantivy"));
    println!("\nH20 benchmark: {sessions} sessions, load average at start: {}", load_average());

    let catalog = HistoryCatalog::open(&catalog_path).unwrap();
    let index = HistoryIndex::open(&index_dir).unwrap();
    catalog.bind_index(index.id()).unwrap();
    let started = Instant::now();
    let (mut generating, mut cataloguing, mut indexing) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for first in (0..sessions).step_by(BATCH) {
        let clock = Instant::now();
        let batch_sessions: Vec<_> =
            (first..(first + BATCH).min(sessions)).map(|n| corpus.session(n)).collect();
        generating += clock.elapsed();

        let clock = Instant::now();
        let mut by_agent: HashMap<String, Vec<_>> = HashMap::new();
        for generated in &batch_sessions {
            by_agent
                .entry(generated.entry.meta.key.agent_id.to_string())
                .or_default()
                .push(generated.entry.meta.clone());
        }
        for (agent, changed) in by_agent {
            catalog.apply(&AgentId::new(agent), &ScanDiff { changed, ..ScanDiff::default() }).unwrap();
        }
        cataloguing += clock.elapsed();

        let clock = Instant::now();
        let mut batch = index.batch().unwrap();
        for generated in &batch_sessions {
            batch.put_session(&generated.entry, &generated.transcript).unwrap();
        }
        batch.commit().unwrap();
        let done: Vec<_> =
            batch_sessions.iter().map(|g| (g.entry.meta.key.clone(), g.entry.meta.stamp)).collect();
        catalog.mark_indexed_batch(&done).unwrap();
        indexing += clock.elapsed();
        if (first + BATCH).is_multiple_of(10_000) {
            println!("  {:>7} sessions after {:>4.0} s", first + BATCH, started.elapsed().as_secs_f64());
        }
    }
    let (index_bytes, segments) = dir_size(&index_dir);
    println!(
        "built in {:.0} s (generating {:.0} s, catalog {:.0} s, index {:.0} s): index {:.0} MB in {segments} segments, catalog {:.0} MB",
        started.elapsed().as_secs_f64(),
        generating.as_secs_f64(),
        cataloguing.as_secs_f64(),
        indexing.as_secs_f64(),
        index_bytes as f64 / 1e6,
        catalog_bytes(&catalog_path) as f64 / 1e6,
    );
    assert_none(&catalog.pending_index(1).unwrap());

    // Reopen the index: a fresh reader, as after a restart.
    drop(index);
    let index = HistoryIndex::open(&index_dir).unwrap();
    for n in [0, sessions / 2, sessions - 1] {
        let hits = index.search(&SearchQuery::new(format!("uniq{n}"))).unwrap();
        assert_eq!(hits.len(), 1, "uniq{n}");
        assert_eq!(hits[0].key.native_id, Corpus::native_id(n));
        assert_eq!(hits[0].item_index, Some(0));
    }

    let cases = cases(&corpus, 40);
    println!("{} queries, load average before the searches: {}", cases.len(), load_average());
    let mut hits_seen = HashMap::new();
    let (cold_search, cold_total) = run_pass(&index, &catalog, &cases, &mut hits_seen);
    report("COLD pass (first run of every query after reopening the index): search only", &cold_search);
    report("COLD pass: search + catalog join", &cold_total);
    let (mut warm_search, mut warm_total) = (HashMap::new(), HashMap::new());
    for _ in 0..5 {
        let (searching, joined) = run_pass(&index, &catalog, &cases, &mut hits_seen);
        merge(&mut warm_search, searching);
        merge(&mut warm_total, joined);
    }
    report("WARM (5 passes): search only", &warm_search);
    report(
        "WARM (5 passes): search + catalog join, the end-to-end figure of the budget (p95 < 50 ms)",
        &warm_total,
    );
    println!("\naverage hits per query (sessions returned, at most 50):");
    let mut names: Vec<_> = hits_seen.keys().copied().collect();
    names.sort_unstable();
    for name in names {
        let (hits, runs) = hits_seen[name];
        println!("  {name:<28} {:.1}", hits as f64 / runs as f64);
    }

    // Listing pages of the catalog.
    let mut listing: HashMap<&'static str, Vec<f64>> = HashMap::new();
    let filters = [
        ("list: first page of 200", SearchFilter::default()),
        (
            "list: agent filter",
            SearchFilter { agents: vec![AgentId::new(AGENTS[1])], ..SearchFilter::default() },
        ),
        (
            "list: project filter",
            SearchFilter { project: Some(Corpus::project_of(3)), ..SearchFilter::default() },
        ),
        (
            "list: model filter",
            SearchFilter { models: vec!["model-gamma".into()], ..SearchFilter::default() },
        ),
        (
            "list: date range",
            SearchFilter {
                updated_from_ms: Some(BASE_MS + SPAN_MS / 2),
                updated_to_ms: Some(BASE_MS + SPAN_MS / 2 + SPAN_MS / 12),
                ..SearchFilter::default()
            },
        ),
    ];
    for (name, filter) in filters {
        for _ in 0..20 {
            let clock = Instant::now();
            let (page, cursor) = catalog.list(&filter, None, 200).unwrap();
            let deep = catalog.list(&filter, cursor.as_ref(), 200).unwrap();
            listing.entry(name).or_default().push(ms(clock.elapsed()));
            assert!(!page.is_empty() && !deep.0.is_empty(), "{name}");
        }
    }
    report("catalog listing (two pages of 200, first and second, per sample)", &listing);

    println!("\nload average at the end: {}", load_average());
    drop((index, catalog));
    let path = dir.path().to_path_buf();
    drop(dir);
    assert!(!path.exists());
    println!("deleted {}", path.display());
}
