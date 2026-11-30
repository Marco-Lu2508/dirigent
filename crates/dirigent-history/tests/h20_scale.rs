//! Test-scale check of the catalog and the index (docs/plans/P1-history-tasks.md, task H20): 2,000 synthetic
//! sessions in four commits, compared with a brute-force oracle. Asserts results, never timing.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod h20_common;
mod support;

use std::collections::{HashMap, HashSet};

use dirigent_history::{
    CatalogEntry, HistoryCatalog, HistoryIndex, ScanDiff, SearchFilter, SearchQuery, SourceLocation,
    turn_chunks,
};
use dirigent_types::AgentId;
use h20_common::synthetic::{AGENTS, BASE_MS, Corpus, SPAN_MS};

const SESSIONS: usize = 2_000;

/// What a session is expected to match: the tokens of every turn document and of the title document.
struct Oracle {
    turns: Vec<HashSet<String>>,
    title: HashSet<String>,
}

fn tokens(text: &str) -> HashSet<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

struct World {
    _dir: tempfile::TempDir,
    catalog: HistoryCatalog,
    index: HistoryIndex,
    corpus: Corpus,
    oracle: HashMap<usize, Oracle>,
}

fn n_of(entry: &CatalogEntry) -> usize {
    entry.meta.key.native_id.parse().unwrap()
}

/// Indexes everything pending in batches of 500, like the service.
fn index_pending(world: &World) -> usize {
    let mut commits = 0;
    loop {
        let pending = world.catalog.pending_index(500).unwrap();
        if pending.is_empty() {
            return commits;
        }
        let mut batch = world.index.batch().unwrap();
        for entry in &pending {
            batch.put_session(entry, &world.corpus.session(n_of(entry)).transcript).unwrap();
        }
        batch.commit().unwrap();
        for entry in &pending {
            world.catalog.mark_indexed(&entry.meta.key, entry.meta.stamp).unwrap();
        }
        commits += 1;
    }
}

fn build() -> World {
    let dir = tempfile::tempdir().unwrap();
    let catalog = HistoryCatalog::open(&dir.path().join("index/history.sqlite3")).unwrap();
    let index = HistoryIndex::open(&dir.path().join("index/tantivy")).unwrap();
    catalog.bind_index(index.id()).unwrap();
    let corpus = Corpus::new(2_000, 4, 20..=60);
    let mut oracle = HashMap::new();
    let mut by_agent: HashMap<&str, Vec<_>> = HashMap::new();
    for n in 0..SESSIONS {
        let generated = corpus.session(n);
        let turns = turn_chunks(&generated.transcript).iter().map(|chunk| tokens(&chunk.text)).collect();
        let title = tokens(generated.entry.meta.title.as_deref().unwrap());
        oracle.insert(n, Oracle { turns, title });
        by_agent.entry(Corpus::agent_of(n)).or_default().push(generated.entry.meta);
    }
    for (agent, metas) in by_agent {
        catalog.apply(&AgentId::new(agent), &ScanDiff { changed: metas, ..ScanDiff::default() }).unwrap();
    }
    let world = World { _dir: dir, catalog, index, corpus, oracle };
    assert_eq!(index_pending(&world), 4, "2,000 sessions in four commits of 500");
    world
}

fn matches(oracle: &Oracle, words: &[String]) -> bool {
    let all_in = |set: &HashSet<String>| words.iter().all(|word| set.contains(word));
    all_in(&oracle.title) || oracle.turns.iter().any(all_in)
}

fn expected(world: &World, words: &[String], keep: impl Fn(usize) -> bool) -> HashSet<usize> {
    (0..SESSIONS).filter(|&n| keep(n) && matches(&world.oracle[&n], words)).collect()
}

fn found(hits: &[dirigent_history::IndexHit]) -> HashSet<usize> {
    hits.iter().map(|hit| hit.key.native_id.parse().unwrap()).collect()
}

#[test]
fn h20_scale_the_catalog_lists_and_filters_2000_sessions() {
    let world = build();
    let (catalog, corpus) = (&world.catalog, &world.corpus);

    // Paging through everything returns each session once, newest first.
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let (page, next) = catalog.list(&SearchFilter::default(), cursor.as_ref(), 500).unwrap();
        seen.extend(page.into_iter().map(|entry| entry.meta));
        match next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen.len(), SESSIONS);
    assert!(seen.windows(2).all(|pair| pair[0].updated_at_ms >= pair[1].updated_at_ms));
    assert_eq!(seen.iter().map(|meta| meta.key.clone()).collect::<HashSet<_>>().len(), SESSIONS);
    for meta in seen.iter().take(25) {
        assert_eq!(
            &corpus.session(meta.key.native_id.parse().unwrap()).entry.meta,
            meta,
            "every field round-trips"
        );
    }

    let count = |filter: SearchFilter| -> usize {
        let mut total = 0;
        let mut cursor = None;
        loop {
            let (page, next) = catalog.list(&filter, cursor.as_ref(), 250).unwrap();
            total += page.len();
            match next {
                Some(next) => cursor = Some(next),
                None => return total,
            }
        }
    };
    for agent in AGENTS {
        let want = (0..SESSIONS).filter(|&n| Corpus::agent_of(n) == agent).count();
        assert_eq!(
            count(SearchFilter { agents: vec![agent.into()], ..SearchFilter::default() }),
            want,
            "{agent}"
        );
    }
    let project = Corpus::project_of(7);
    let want = (0..SESSIONS).filter(|&n| Corpus::project_of(n) == project).count();
    assert!(want > 0);
    assert_eq!(count(SearchFilter { project: Some(project), ..SearchFilter::default() }), want);
    assert_eq!(
        count(SearchFilter { project: Some("/home/dev".into()), ..SearchFilter::default() }),
        SESSIONS
    );
    let (from, to) = (BASE_MS + SPAN_MS / 3, BASE_MS + SPAN_MS / 2);
    let want = seen.iter().filter(|meta| (from..=to).contains(&meta.updated_at_ms)).count();
    assert!(want > 50 && want < SESSIONS);
    assert_eq!(
        count(SearchFilter {
            updated_from_ms: Some(from),
            updated_to_ms: Some(to),
            ..SearchFilter::default()
        }),
        want
    );
    let two_models = (0..SESSIONS).filter(|n| n % 3 == 0).count();
    let beta = (0..SESSIONS).filter(|n| n % 4 == 1 || (n % 3 == 0 && (n + 1) % 4 == 1)).count();
    assert_eq!(count(SearchFilter { models: vec!["model-beta".into()], ..SearchFilter::default() }), beta);
    assert!(two_models > 0);
}

#[test]
fn h20_scale_search_agrees_with_a_brute_force_oracle() {
    let world = build();
    let index = &world.index;

    // Every session is found by its own marker, at its first turn, with the marker highlighted.
    for n in (0..SESSIONS).step_by(97) {
        let marker = format!("uniq{n}");
        let hits = index.search(&SearchQuery::new(marker.clone())).unwrap();
        assert_eq!(found(&hits), HashSet::from([n]), "{marker}");
        assert_eq!(hits[0].item_index, Some(0));
        let snippet = hits[0].snippet.as_ref().unwrap();
        assert!(
            snippet.highlights.iter().all(|range| snippet.text[range.clone()].eq_ignore_ascii_case(&marker))
        );
        assert!(!snippet.highlights.is_empty(), "{snippet:?}");
    }

    // Words from the head, the middle and the tail of the distribution, alone and combined, with and without filters.
    let vocabulary = &world.corpus.vocabulary;
    let pick = |rank: usize| vocabulary.word(rank).to_owned();
    let queries: Vec<Vec<String>> = vec![
        vec![pick(3)],
        vec![pick(40)],
        vec![pick(300), pick(5)],
        vec![pick(900)],
        vec![pick(1500), pick(1501)],
        vec![pick(60), pick(61), pick(62)],
        vec![pick(1990)],
    ];
    for words in &queries {
        let text = words.join(" ");
        let plain = index.search(&SearchQuery { limit: 100, ..SearchQuery::new(text.clone()) }).unwrap();
        let want = expected(&world, words, |_| true);
        assert_eq!(plain.len(), want.len().min(100), "{text}");
        assert!(found(&plain).is_subset(&want), "{text}: every hit matches");
        if want.len() <= 100 {
            assert_eq!(found(&plain), want, "{text}");
        }
        let agent = AGENTS[2];
        let filter = SearchFilter { agents: vec![agent.into()], ..SearchFilter::default() };
        let hits =
            index.search(&SearchQuery { filter, limit: 100, ..SearchQuery::new(text.clone()) }).unwrap();
        let want = expected(&world, words, |n| Corpus::agent_of(n) == agent);
        assert_eq!(hits.len(), want.len().min(100), "{text} with the agent filter");
        assert!(found(&hits).is_subset(&want), "{text}: every hit matches and has the agent");
        if want.len() <= 100 {
            assert_eq!(found(&hits), want);
        }
        let (from, to) = (BASE_MS + SPAN_MS / 4, BASE_MS + SPAN_MS / 2);
        let filter =
            SearchFilter { updated_from_ms: Some(from), updated_to_ms: Some(to), ..SearchFilter::default() };
        let hits =
            index.search(&SearchQuery { filter, limit: 100, ..SearchQuery::new(text.clone()) }).unwrap();
        let ranged = |n: usize| {
            let at = world.corpus.session(n).entry.meta.updated_at_ms;
            (from..=to).contains(&at)
        };
        let want = expected(&world, words, ranged);
        assert_eq!(hits.len(), want.len().min(100), "{text} with the date filter");
        assert!(found(&hits).is_subset(&want), "{text}: every hit matches and is in the range");
        if want.len() <= 100 {
            assert_eq!(found(&hits), want);
        }
    }
}

#[test]
fn h20_scale_removed_and_replaced_sessions_leave_no_documents_behind() {
    let world = build();
    let (catalog, index, corpus) = (&world.catalog, &world.index, &world.corpus);

    // Sessions whose number is a multiple of 20 disappear from their agent's store.
    let mut by_agent: HashMap<&str, Vec<SourceLocation>> = HashMap::new();
    for n in (0..SESSIONS).step_by(20) {
        by_agent.entry(Corpus::agent_of(n)).or_default().push(corpus.session(n).entry.meta.location);
    }
    for (agent, removed) in by_agent {
        catalog.apply(&AgentId::new(agent), &ScanDiff { removed, ..ScanDiff::default() }).unwrap();
    }
    let gone = catalog.pending_removals(1_000).unwrap();
    assert_eq!(gone.len(), 100);
    let mut batch = index.batch().unwrap();
    for key in &gone {
        batch.remove_session(key).unwrap();
    }
    batch.commit().unwrap();
    catalog.mark_removed(&gone).unwrap();
    let left_over = catalog.pending_removals(10).unwrap();
    assert!(left_over.is_empty(), "{left_over:?}");
    let mut remaining = 0;
    let mut cursor = None;
    loop {
        let (page, next) = catalog.list(&SearchFilter::default(), cursor.as_ref(), 500).unwrap();
        remaining += page.len();
        match next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(remaining, SESSIONS - 100);

    for n in [0, 20, 1_980, 1, 21, 1_999] {
        let hits = index.search(&SearchQuery::new(format!("uniq{n}"))).unwrap();
        assert_eq!(hits.len(), usize::from(n % 20 != 0), "session {n}");
    }
    // Everything that matched a removed session no longer does.
    let words = vec![corpus.vocabulary.word(500).to_owned()];
    let want = expected(&world, &words, |n| n % 20 != 0);
    let hits = index.search(&SearchQuery { limit: 100, ..SearchQuery::new(words[0].clone()) }).unwrap();
    assert!(want.len() <= 100, "the word is rare enough for one page");
    assert_eq!(found(&hits), want);
    assert!(found(&hits).iter().all(|n| n % 20 != 0));
}
