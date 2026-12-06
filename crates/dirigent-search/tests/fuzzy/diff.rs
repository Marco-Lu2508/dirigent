//! Differential test (ED11b): the current scorer must return exactly what the frozen ED11 snapshot (`reference`)
//! returns: same scores, same ranges, same order. Covers the 200 fixture paths, 20,000 generated paths and 60 queries.

use std::fs;

use dirigent_search::fuzzy;

use super::reference;

/// `(path, score, match ranges)`: a comparable form of one result.
type Row = (String, u32, Vec<(u32, u32)>);

/// Byte offset of the file name inside a relative path (same rule as the acceptance tests).
fn basename_of(path: &str) -> usize {
    path.rfind('/').map_or(0, |i| i + 1)
}

/// The 200 fixture paths.
fn fixture() -> Vec<(String, usize)> {
    let text =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fuzzy/paths.txt")).unwrap();
    text.lines().filter(|l| !l.is_empty()).map(|l| (l.to_string(), basename_of(l))).collect()
}

/// Deterministic xorshift generator, so the 20,000 paths and the generated queries are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }
}

/// `count` synthetic paths with mixed case, separators, dots, dashes, unicode and deep trees.
fn generated(count: usize) -> Vec<(String, usize)> {
    const DIRS: [&str; 10] = [
        "src",
        "tests",
        "src/util",
        "src/UI",
        "benches",
        "docs/plans",
        "web/lib",
        "crates/dirigent-core/src",
        "café",
        "a/b/c",
    ];
    const NAMES: [&str; 14] = [
        "file_finder",
        "main",
        "lib",
        "Editor_View",
        "Toolbar",
        "fuzzy-match",
        "readme",
        "config",
        "CHANGELOG",
        "http_client",
        "atomic write",
        "café_plan",
        "ws.hub",
        "x",
    ];
    const EXTS: [&str; 5] = ["rs", "ts", "md", "toml", ""];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    (0..count)
        .map(|i| {
            let dir = DIRS[rng.below(DIRS.len())];
            let name = NAMES[rng.below(NAMES.len())];
            let ext = EXTS[rng.below(EXTS.len())];
            let path =
                if ext.is_empty() { format!("{dir}/{name}{i}") } else { format!("{dir}/{name}_{i}.{ext}") };
            let basename = basename_of(&path);
            (path, basename)
        })
        .collect()
}

/// The 60 queries: single and multi token, uppercase, separators, empty, longer than the path, no match, unicode.
fn queries() -> Vec<String> {
    let mut out: Vec<String> = [
        "",
        "   ",
        "lib",
        "LIB",
        "main",
        "Main.rs",
        "src/main",
        "file finder",
        "ff",
        "a b c",
        "toolbar tsx",
        "zzzz",
        "café",
        "CAFÉ",
        "readme.md",
        "fz",
        "_",
        "/",
        "e m",
        "editor view",
        "x",
        "core src",
        "ws hub",
        "http client",
        "atomic write",
        "changelog",
        "CHANGELOG.md",
        "config.toml",
        "bench rs",
        "util main",
        "src ui tool",
        "dirigent core",
        "a/b",
        "src/util/file_finder.rs extra words that make this query longer than any path",
        "rs rs rs",
        "é",
        "-",
        ". md",
        "ui",
        "search",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    // Generated queries: random subsequences of random paths, sometimes upper-cased, sometimes two tokens.
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let pool = generated(400);
    while out.len() < 60 {
        let (path, _) = &pool[rng.below(pool.len())];
        let chars: Vec<char> = path.chars().collect();
        let mut q = String::new();
        for _ in 0..(2 + rng.below(4)) {
            let c = chars[rng.below(chars.len())];
            if c.is_alphanumeric() {
                q.push(if rng.below(3) == 0 { c.to_ascii_uppercase() } else { c });
            }
        }
        if rng.below(2) == 0 {
            q.push(' ');
            q.push_str("zq");
        }
        out.push(q);
    }
    assert_eq!(out.len(), 60);
    out
}

fn new_rows(v: Vec<fuzzy::FileMatch>) -> Vec<Row> {
    v.into_iter().map(|m| (m.path.into_string(), m.score, m.match_ranges)).collect()
}

fn ref_rows(v: Vec<reference::FileMatch>) -> Vec<Row> {
    v.into_iter().map(|m| (m.path.into_string(), m.score, m.match_ranges)).collect()
}

#[test]
fn differential_rank_and_score_match_reference() {
    let small = fixture();
    let big = generated(20_000);
    let small_refs: Vec<(&str, usize)> = small.iter().map(|(p, b)| (p.as_str(), *b)).collect();
    let big_refs: Vec<(&str, usize)> = big.iter().map(|(p, b)| (p.as_str(), *b)).collect();
    let queries = queries();
    assert_eq!(small.len(), 200);
    assert_eq!(big.len(), 20_000);

    for query in &queries {
        for (name, set) in [("fixture", &small_refs), ("generated", &big_refs)] {
            for limit in [fuzzy::MAX_LIMIT, 7] {
                let got = new_rows(fuzzy::rank(query, set, limit));
                let want = ref_rows(reference::rank(query, set, limit));
                assert_eq!(got, want, "rank({query:?}) over {name}, limit {limit}");
            }
        }
        for (path, basename) in small_refs.iter().chain(big_refs.iter()) {
            let got = fuzzy::score(query, path, *basename).map(|s| (s.score, s.match_ranges));
            let want = reference::score(query, path, *basename).map(|s| (s.score, s.match_ranges));
            assert_eq!(got, want, "score({query:?}, {path:?}, {basename})");
        }
    }
}
