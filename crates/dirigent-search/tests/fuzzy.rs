//! Acceptance tests of ED11: the fuzzy scorer and its ranking. The fixture `tests/fixtures/fuzzy/paths.txt` holds 200
//! hand-written repository paths (mixed case, camelCase, separators, unicode). The expected top lists were computed
//! with an independent port of the scoring rules and written here literally.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::print_stdout)]

use std::fs;
use std::time::{Duration, Instant};

use dirigent_search::fuzzy::{FileMatch, MAX_LIMIT, rank, score};

/// Frozen snapshot of the merged ED11 scorer, the oracle of the differential test (ED11b).
#[allow(clippy::pedantic, missing_docs, dead_code)]
#[path = "fuzzy/reference.rs"]
mod reference;

/// Differential test of ED11b: the current scorer equals the snapshot exactly.
#[path = "fuzzy/diff.rs"]
mod diff;

/// Byte offset of the file name inside a relative path.
fn basename_of(path: &str) -> usize {
    path.rfind('/').map_or(0, |i| i + 1)
}

/// The 200 fixture paths with their basename offsets.
fn load() -> Vec<(String, usize)> {
    let text =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fuzzy/paths.txt")).unwrap();
    text.lines().filter(|l| !l.is_empty()).map(|l| (l.to_string(), basename_of(l))).collect()
}

fn refs(paths: &[(String, usize)]) -> Vec<(&str, usize)> {
    paths.iter().map(|(p, b)| (p.as_str(), *b)).collect()
}

/// The first `n` matched paths for `query` over the fixture.
fn top(query: &str, n: usize) -> Vec<String> {
    let owned = load();
    rank(query, &refs(&owned), n).into_iter().map(|m: FileMatch| m.path.into_string()).collect()
}

/// Expected top results of the fixture, one row per query, computed by the independent port.
const TOP: &[(&str, &[&str])] = &[
    (
        "lib",
        &[
            "crates/dirigent-files/src/lib.rs",
            "crates/dirigent-editor/src/lib.rs",
            "crates/dirigent-redact/src/lib.rs",
        ],
    ),
    ("main", &["main.rs", "src/Main.rs", "tests/main_smoke.rs"]),
    ("ff", &["src/util/fileFinder.rs", "src/util/file_finder.rs", "examples/file_finder_demo.rs"]),
    (
        "abc",
        &[
            "crates/dirigent-ui/src/transcript/markdown_block.rs",
            "crates/dirigent-core/tests/fixtures/codex/basic.jsonl",
            "docs/adr/0002-websocket-hub.md",
        ],
    ),
    ("readme", &["README.md", "data/sample/README.md", "data/sample/readme_utf8.md"]),
    ("cargo", &["Cargo.lock", "Cargo.toml", ".cargo/config.toml"]),
    (
        "fuzzy",
        &[
            "benches/fuzzy_bench.rs",
            "crates/dirigent-search/src/fuzzy.rs",
            "crates/dirigent-search/tests/fuzzy.rs",
        ],
    ),
    ("editor", &["docs/plans/P2-editor.md", "docs/plans/P2-editor-2.md", "docs/plans/P2-editor-tasks-1.md"]),
    ("config", &[".cargo/config.toml", "src/net/tls_config.rs", "config/Dirigent.local.toml"]),
    ("index", &["benches/index_bench.rs", "web/lib/fileIndex.ts", "web/lib/FileIndex.test.ts"]),
    (
        "ws hub",
        &[
            "crates/dirigent-server/tests/ws_hub.rs",
            "docs/adr/0002-websocket-hub.md",
            "web/hooks/useDebouncedValue.ts",
        ],
    ),
    ("file finder", &["src/util/fileFinder.rs", "src/util/file_finder.rs", "examples/file_finder_demo.rs"]),
    ("toolbar", &["src/UI/Toolbar.tsx", "src/ui/toolbar.css"]),
    (
        "codex",
        &[
            "crates/dirigent-core/tests/codex_fixtures.rs",
            "crates/dirigent-core/src/agent/codex_parser.rs",
            "config/dirigent.example.toml",
        ],
    ),
    ("queue", &["crates/dirigent-core/src/session/queue.rs", "crates/dirigent-core/tests/queue_flush.rs"]),
    (
        "atomic write",
        &["crates/dirigent-files/src/atomic_write.rs", "crates/dirigent-files/tests/atomic_write.rs"],
    ),
    ("CHANGELOG", &["CHANGELOG.md"]),
    ("bench", &["benches/fuzzy_bench.rs", "benches/index_bench.rs", ".github/workflows/bench.yml"]),
    ("http client", &["src/net/httpClient.rs", "web/lib/httpClient.ts", "src/net/http_client.rs"]),
    ("find bar", &["crates/dirigent-ui/src/editor/find_bar.rs", "crates/dirigent-ui/src/finder/keyboard.rs"]),
];

// Test 1: subsequence match, ranges and rejection.
#[test]
fn t01_subsequence_and_ranges() {
    let hit = score("lib", "src/lib.rs", 4).expect("lib matches src/lib.rs");
    assert_eq!(hit.match_ranges, vec![(4, 7)]);
    assert!(score("lib", "src/cli.rs", 4).is_none());
    assert!(score("zz", "src/lib.rs", 4).is_none());
}

// Test 2: a basename hit beats a directory hit (the basename bonus).
#[test]
fn t02_basename_beats_directory() {
    let paths = [("src/main/a.rs", 9), ("main.rs", 0)];
    let got = rank("main", &paths, 10);
    assert_eq!(&*got[0].path, "main.rs");
    // The basename bonus alone is 4 characters times 12 = 48 points. Without it the margin is only 4 points, so a
    // check on the gap also catches the mutant that drops the bonus.
    let gap = got[0].score - got[1].score;
    assert!(gap >= 40, "basename gap was {gap}, expected at least 40");
}

// Extra for M5: an exact file-name match adds 64 points over a longer file name with the same matched characters.
#[test]
fn exact_basename_adds_64() {
    let exact = score("lib.rs", "src/lib.rs", 4).unwrap().score;
    let longer = score("lib.rs", "src/lib.rs.bak", 4).unwrap().score;
    assert_eq!(exact - longer, 64, "exact {exact}, longer {longer}");
}

// Test 3: word boundary beats a mid-word match.
#[test]
fn t03_word_boundary() {
    let good = score("ff", "file_finder.rs", 0).unwrap().score;
    let bad = score("ff", "stuffed.rs", 0).unwrap().score;
    assert!(good > bad, "file_finder {good} must beat stuffed {bad}");
}

// Test 4: a consecutive run beats separated characters.
#[test]
fn t04_consecutive_run() {
    let run = score("abc", "abc_x", 0).unwrap().score;
    let spread = score("abc", "a_b_c", 0).unwrap().score;
    assert!(run > spread, "abc_x {run} must beat a_b_c {spread}");
}

// Test 5: exact top lists over the fixture.
#[test]
fn t05_fixture_top_lists() {
    for (query, expected) in TOP {
        let got = top(query, expected.len());
        let got: Vec<&str> = got.iter().map(String::as_str).collect();
        assert_eq!(got, expected.to_vec(), "query {query:?}");
    }
}

// Test 6: the limit is capped at 100.
#[test]
fn t06_limit_capped() {
    let owned = load();
    let got = rank("tests", &refs(&owned), 500);
    assert_eq!(got.len(), MAX_LIMIT);
    assert_eq!(MAX_LIMIT, 100);
}

// Test 7: an empty query returns the first `limit` paths in index order with score 0 and no ranges.
#[test]
fn t07_empty_query_keeps_order() {
    let owned = load();
    for query in ["", "   "] {
        let got = rank(query, &refs(&owned), 5);
        assert_eq!(got.len(), 5);
        for (i, m) in got.iter().enumerate() {
            assert_eq!(*m.path, *owned[i].0);
            assert_eq!(m.score, 0);
            assert_eq!(m.match_ranges, Vec::<(u32, u32)>::new());
        }
    }
    assert_eq!(rank("", &refs(&owned), 0), Vec::<FileMatch>::new());
}

// Extra: merged ranges, unicode case folding and determinism.
#[test]
fn ranges_merge_and_unicode_fold() {
    assert_eq!(score("abc", "abc_x", 0).unwrap().match_ranges, vec![(0, 3)]);
    assert_eq!(score("ff", "a_b_c_f_f", 0).unwrap().match_ranges, vec![(6, 7), (8, 9)]);
    assert_eq!(score("café", "docs/café-plan.md", 5).unwrap().match_ranges, vec![(5, 9)]);
    assert!(score("CAFÉ", "docs/café-plan.md", 5).is_some());
}

#[test]
fn ties_break_by_length_then_path() {
    let owned = load();
    let first = rank("lib", &refs(&owned), 100);
    let second = rank("lib", &refs(&owned), 100);
    assert_eq!(first, second, "ranking must be deterministic");
    let lens: Vec<usize> = first.iter().map(|m| m.path.len()).collect();
    for (s, pair) in first.windows(2).map(|w| (w[0].score, w[1].score)).enumerate() {
        if pair.0 == pair.1 {
            assert!(lens[s] <= lens[s + 1]);
        }
    }
}

/// Deterministic path generator: a repository-like tree of `count` files.
fn generated(count: usize) -> Vec<(String, usize)> {
    const CRATES: [&str; 8] = ["core", "ui", "server", "files", "search", "editor", "bench", "types"];
    const DIRS: [&str; 4] = ["src", "tests", "src/util", "src/ui"];
    const NAMES: [&str; 8] =
        ["file_finder", "main", "lib", "editor_view", "Toolbar", "fuzzy_match", "readme", "config"];
    const EXTS: [&str; 3] = ["rs", "ts", "md"];
    (0..count)
        .map(|i| {
            let path = format!(
                "crates/dirigent-{}/{}/{}_{}.{}",
                CRATES[i % 8],
                DIRS[(i / 8) % 4],
                NAMES[(i / 32) % 8],
                i,
                EXTS[(i / 256) % 3]
            );
            let basename = basename_of(&path);
            (path, basename)
        })
        .collect()
}

/// Performance budget (D13): ranking 100,000 paths, p95 over 50 queries, must stay under 50 ms in release mode.
/// Run with: `cargo test -p dirigent-search --release --test fuzzy -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark: run once in release mode"]
fn perf_rank_100k_p95() {
    let paths = generated(100_000);
    let borrowed = refs(&paths);
    let queries = [
        "file", "main", "lib", "ff", "editor", "toolbar", "cfg", "fmatch", "rs", "readme", "core src",
        "ui tool", "search", "bench", "types", "config", "srv", "util", "fz", "mdx",
    ];
    let mut times: Vec<Duration> = Vec::with_capacity(50);
    for i in 0..50 {
        let query = queries[i % queries.len()];
        let start = Instant::now();
        let got = rank(query, &borrowed, MAX_LIMIT);
        times.push(start.elapsed());
        assert!(got.len() <= MAX_LIMIT);
    }
    times.sort();
    let p95 = times[47];
    println!(
        "rank 100k paths, 50 queries: p95 = {:.2} ms, max = {:.2} ms",
        p95.as_secs_f64() * 1000.0,
        times[49].as_secs_f64() * 1000.0
    );
    assert!(p95 < Duration::from_millis(50), "p95 {p95:?} is over the 50 ms budget");
}
