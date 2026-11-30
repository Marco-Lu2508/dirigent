//! Tests of how batches behave: the last version of a session wins, and searches on other threads see committed
//! sessions only (docs/plans/P1-history-tasks.md, task H20, tests 7 and 8 under concurrency).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod h20_common;
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dirigent_history::{HistoryIndex, SearchQuery};
use h20_common::{assert_none, chat, natives, put, search, titled};

#[test]
fn h20_a_session_put_twice_in_one_batch_keeps_only_the_last_version() {
    let index = HistoryIndex::in_memory().unwrap();
    let mut batch = index.batch().unwrap();
    batch
        .put_session(&titled("a1", "s1", "First title", 1_000), &chat(&[("version one words", "reply")]))
        .unwrap();
    batch
        .put_session(&titled("a1", "s1", "Second title", 2_000), &chat(&[("version two words", "reply")]))
        .unwrap();
    batch.commit().unwrap();
    assert_none(&search(&index, "one"));
    assert_none(&search(&index, "first"));
    assert_eq!(natives(&search(&index, "two")), ["s1"]);
    assert_eq!(natives(&search(&index, "second")), ["s1"]);
    // Removing and putting back in one batch keeps the new documents.
    let mut batch = index.batch().unwrap();
    batch.remove_session(&"a1:s1".parse().unwrap()).unwrap();
    batch
        .put_session(&titled("a1", "s1", "Third title", 3_000), &chat(&[("version three words", "reply")]))
        .unwrap();
    batch.commit().unwrap();
    assert_none(&search(&index, "two"));
    assert_eq!(natives(&search(&index, "three")), ["s1"]);
}

#[test]
fn h20_searches_on_other_threads_while_a_batch_is_written_and_committed() {
    let index = Arc::new(HistoryIndex::in_memory().unwrap());
    put(&index, &titled("a1", "s0", "Zero", 1_000), &chat(&[("needle zero", "x")]));
    let stop = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..3)
        .map(|_| {
            let (index, stop) = (Arc::clone(&index), Arc::clone(&stop));
            std::thread::spawn(move || {
                let mut last = 0;
                while !stop.load(Ordering::Relaxed) {
                    let found = index.search(&SearchQuery::new("needle")).unwrap().len();
                    assert!(found >= last, "committed sessions never disappear: {found} after {last}");
                    last = found;
                }
                last
            })
        })
        .collect();
    for n in 1..30 {
        let text = format!("needle {n}");
        put(&index, &titled("a1", &format!("s{n}"), "More", 1_000 + n), &chat(&[(text.as_str(), "x")]));
    }
    stop.store(true, Ordering::Relaxed);
    for reader in readers {
        assert!(reader.join().unwrap() <= 30);
    }
    assert_eq!(search(&index, "needle").len(), 30);
}
