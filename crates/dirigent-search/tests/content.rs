//! Acceptance tests of ED12: content search over the path index with the binary guard, size cap, case and whole-word
//! options, regex and literal modes, invalid patterns, the result budget, cancellation and a small performance smoke
//! test. Fixtures are synthetic and written by hand into a temporary directory.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dirigent_files::WorkspaceRoot;
use dirigent_search::CancelToken;
use dirigent_search::content::search_content;
use dirigent_search::index::IndexHandle;
use dirigent_types::{ContentMatch, SearchEvent, SearchOptions};

/// Writes `bytes` to `root/rel`, creating parent directories.
fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Builds the index of `root` and waits until the background build is swapped in.
async fn index_of(root: &Path) -> (IndexHandle, WorkspaceRoot) {
    let ws = WorkspaceRoot::register(root).unwrap();
    let handle = IndexHandle::open(ws.clone());
    assert!(handle.rebuild());
    let deadline = Instant::now() + Duration::from_secs(60);
    while handle.status().building || handle.status().built_at_ms == 0 {
        assert!(Instant::now() < deadline, "index build timed out");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    (handle, ws)
}

/// Runs a search and returns every event in order.
fn run(
    index: &IndexHandle,
    ws: &WorkspaceRoot,
    query: &str,
    opts: &SearchOptions,
    cancel: &CancelToken,
) -> Vec<SearchEvent> {
    let events = Mutex::new(Vec::new());
    search_content(index, ws, query, opts, cancel, &|e| events.lock().unwrap().push(e));
    events.into_inner().unwrap()
}

/// All matches of the batches in `events`, in order.
fn matches_of(events: &[SearchEvent]) -> Vec<ContentMatch> {
    events
        .iter()
        .filter_map(|e| match e {
            SearchEvent::Batch { matches } => Some(matches.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The `Done` event of `events`, if any.
fn done_of(events: &[SearchEvent]) -> Option<(bool, u64)> {
    events.iter().find_map(|e| match e {
        SearchEvent::Done { truncated, elapsed_ms } => Some((*truncated, *elapsed_ms)),
        _ => None,
    })
}

fn opts() -> SearchOptions {
    SearchOptions::default()
}

#[tokio::test(flavor = "multi_thread")]
async fn literal_search_skips_binary_and_large_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(root, "a.txt", b"one\nfoo two\nthree\nfour\nfoo five\n");
    write(root, "bin.dat", b"foo\0\0foo\n");
    let big = "foo\n".repeat(3 * 1024 * 1024 / 4);
    write(root, "big.txt", big.as_bytes());
    let (index, ws) = index_of(root).await;
    let events = run(&index, &ws, "foo", &opts(), &CancelToken::new());
    let found = matches_of(&events);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|m| m.path.as_str() == "a.txt"));
    assert_eq!(found.iter().map(|m| m.line).collect::<Vec<_>>(), vec![2, 5]);
    assert_eq!(done_of(&events), Some((false, done_of(&events).unwrap().1)));
}

#[tokio::test(flavor = "multi_thread")]
async fn case_sensitivity_changes_the_match_set() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "a.txt", b"one\nfoo two\nthree\nfour\nfoo five\n");
    let (index, ws) = index_of(tmp.path()).await;
    let insensitive = SearchOptions { case_sensitive: false, ..opts() };
    let found = matches_of(&run(&index, &ws, "FOO", &insensitive, &CancelToken::new()));
    assert_eq!(found.iter().map(|m| m.line).collect::<Vec<_>>(), vec![2, 5]);
    let sensitive = SearchOptions { case_sensitive: true, ..opts() };
    let none = matches_of(&run(&index, &ws, "FOO", &sensitive, &CancelToken::new()));
    assert_eq!(none, Vec::<ContentMatch>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn whole_word_match_reports_one_based_column() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "w.txt", b"foobar foo\n");
    let (index, ws) = index_of(tmp.path()).await;
    let whole = SearchOptions { whole_word: true, ..opts() };
    let found = matches_of(&run(&index, &ws, "foo", &whole, &CancelToken::new()));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].col, 8);
}

#[tokio::test(flavor = "multi_thread")]
async fn regex_mode_differs_from_literal_mode() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "r.txt", b"foo\na fo+ b\n");
    let (index, ws) = index_of(tmp.path()).await;
    let re = SearchOptions { regex: true, ..opts() };
    assert_eq!(matches_of(&run(&index, &ws, "fo+", &re, &CancelToken::new())).len(), 2);
    let lit = SearchOptions { regex: false, ..opts() };
    let found = matches_of(&run(&index, &ws, "fo+", &lit, &CancelToken::new()));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_regex_fails_once_without_done() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "a.txt", b"foo\n");
    let (index, ws) = index_of(tmp.path()).await;
    let re = SearchOptions { regex: true, ..opts() };
    let events = run(&index, &ws, "(", &re, &CancelToken::new());
    let failed = events.iter().filter(|e| matches!(e, SearchEvent::Failed { .. })).count();
    assert_eq!(failed, 1, "{events:?}");
    assert!(done_of(&events).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn budget_stops_at_max_results() {
    let tmp = tempfile::tempdir().unwrap();
    let body = "foo\n".repeat(500);
    write(tmp.path(), "many.txt", body.as_bytes());
    let (index, ws) = index_of(tmp.path()).await;
    let capped = SearchOptions { max_results: 100, ..opts() };
    let events = run(&index, &ws, "foo", &capped, &CancelToken::new());
    assert_eq!(matches_of(&events).len(), 100);
    assert_eq!(done_of(&events).map(|d| d.0), Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_after_first_batch_sends_no_further_batch() {
    let tmp = tempfile::tempdir().unwrap();
    // 250 matches in one file: three batches (100, 100, 50) if nothing is cancelled.
    write(tmp.path(), "long.txt", "foo\n".repeat(250).as_bytes());
    let (index, ws) = index_of(tmp.path()).await;
    let cancel = CancelToken::new();
    let events = Mutex::new(Vec::new());
    let batches = Mutex::new(0usize);
    search_content(&index, &ws, "foo", &opts(), &cancel, &|e| {
        if matches!(e, SearchEvent::Batch { .. }) {
            let mut n = batches.lock().unwrap();
            *n += 1;
            if *n == 1 {
                cancel.cancel();
            }
        }
        events.lock().unwrap().push(e);
    });
    let events = events.into_inner().unwrap();
    assert_eq!(matches_of(&events).len(), 100, "no batch may follow the cancelling one");
    assert_eq!(done_of(&events).map(|d| d.0), Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn first_batch_of_20000_small_files_is_fast() {
    let tmp = tempfile::tempdir().unwrap();
    for dir in 0..200 {
        for file in 0..100 {
            let body = format!("line one\nfind the needle {dir}-{file} here\n{}\n", "x".repeat(120));
            write(tmp.path(), &format!("d{dir:03}/f{file:03}.txt"), body.as_bytes());
        }
    }
    let (index, ws) = index_of(tmp.path()).await;
    let started = Instant::now();
    let first = Mutex::new(None);
    let cancel = CancelToken::new();
    search_content(&index, &ws, "needle", &opts(), &cancel, &|e| {
        if matches!(e, SearchEvent::Batch { .. }) && first.lock().unwrap().is_none() {
            *first.lock().unwrap() = Some(started.elapsed());
            cancel.cancel();
        }
    });
    let elapsed = first.into_inner().unwrap().expect("no batch was sent");
    assert!(elapsed < Duration::from_secs(3), "first batch took {elapsed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_trims_on_char_boundaries_with_multibyte_text() {
    let tmp = tempfile::tempdir().unwrap();
    // Emoji and CJK before the hit push the cut of the 200-char preview across multi-byte characters.
    let line = format!("{}foo{}", "🎉中文".repeat(150), "🎉".repeat(300));
    write(tmp.path(), "mb.txt", format!("{line}\n").as_bytes());
    let (index, ws) = index_of(tmp.path()).await;
    let found = matches_of(&run(&index, &ws, "foo", &opts(), &CancelToken::new()));
    assert_eq!(found.len(), 1);
    let m = &found[0];
    let chars = m.preview.chars().count();
    assert!(chars <= 200, "preview has {chars} chars");
    assert!(m.preview.contains("foo"));
    let lead = u32::try_from("🎉中文".repeat(150).chars().count()).unwrap();
    assert_eq!(m.col, lead + 1, "first hit follows the lead text");
    for (a, b) in &m.ranges {
        let slice: String = m.preview.chars().skip(*a as usize).take((b - a) as usize).collect();
        assert_eq!(slice, "foo");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_progress_of_later_files() {
    let tmp = tempfile::tempdir().unwrap();
    // The first file holds exactly one batch of matches, so the cancel lands on a batch boundary. The following 600
    // files are empty: the per-line check never runs on them, so only the per-file check stops the walk before the
    // Progress event at 500 files.
    write(tmp.path(), "a_many.txt", "foo\n".repeat(100).as_bytes());
    for i in 0..600 {
        write(tmp.path(), &format!("z/empty{i:04}.txt"), b"");
    }
    let (index, ws) = index_of(tmp.path()).await;
    let cancel = CancelToken::new();
    let events = Mutex::new(Vec::new());
    search_content(&index, &ws, "foo", &opts(), &cancel, &|e| {
        let is_batch = matches!(e, SearchEvent::Batch { .. });
        events.lock().unwrap().push(e);
        if is_batch {
            cancel.cancel();
        }
    });
    let events = events.into_inner().unwrap();
    let first_batch = events.iter().position(|e| matches!(e, SearchEvent::Batch { .. })).expect("no batch");
    let later_progress =
        events[first_batch + 1..].iter().filter(|e| matches!(e, SearchEvent::Progress { .. })).count();
    assert_eq!(later_progress, 0, "files were scanned after the cancel: {events:?}");
    assert_eq!(done_of(&events).map(|d| d.0), Some(true));
}
