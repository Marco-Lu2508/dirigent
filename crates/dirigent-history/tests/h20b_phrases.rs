//! Phrase queries of frequent words (task H20b): the word-pair index must give the same sessions as a brute-force
//! scan of the text, for phrases of two to five words, and keep doing so after the index is reopened.

#![allow(clippy::cast_possible_truncation, clippy::expect_used, clippy::unwrap_used)]

mod h20_common;
mod support;

use std::collections::HashSet;

use dirigent_history::{HistoryIndex, SearchQuery, turn_chunks};
use h20_common::synthetic::{Corpus, Rng};

const SESSIONS: usize = 3_000;

fn words(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Every document of the corpus (title or turn) as its word list, with the session number.
fn documents(corpus: &Corpus) -> Vec<(usize, Vec<String>)> {
    let mut docs = Vec::new();
    for n in 0..SESSIONS {
        let generated = corpus.session(n);
        docs.push((n, words(generated.entry.meta.title.as_deref().unwrap())));
        for chunk in turn_chunks(&generated.transcript) {
            docs.push((n, words(&chunk.text)));
        }
    }
    docs
}

fn oracle(docs: &[(usize, Vec<String>)], phrase: &[String]) -> HashSet<usize> {
    docs.iter()
        .filter(|(_, doc)| doc.windows(phrase.len()).any(|window| window == phrase))
        .map(|(n, _)| *n)
        .collect()
}

fn found(index: &HistoryIndex, phrase: &[String]) -> HashSet<usize> {
    let mut query = SearchQuery::new(format!("\"{}\"", phrase.join(" ")));
    query.limit = 100;
    let hits = index.search(&query).unwrap();
    assert_eq!(hits.len(), hits.iter().map(|h| &h.key).collect::<HashSet<_>>().len(), "one hit per session");
    hits.iter().map(|hit| hit.key.native_id.parse().unwrap()).collect()
}

fn check(index: &HistoryIndex, docs: &[(usize, Vec<String>)], phrases: &[Vec<String>]) -> (usize, usize) {
    let (mut exact, mut capped) = (0, 0);
    for phrase in phrases {
        let (want, got) = (oracle(docs, phrase), found(index, phrase));
        assert!(got.is_subset(&want), "{phrase:?}: hits outside the oracle: {:?}", got.difference(&want));
        if want.len() <= 90 {
            assert_eq!(got, want, "{phrase:?}");
            exact += 1;
        } else {
            assert!(got.len() >= 50, "{phrase:?}: a frequent phrase fills most of the page: {}", got.len());
            capped += 1;
        }
    }
    (exact, capped)
}

#[test]
fn h20b_phrases_match_a_brute_force_scan_before_and_after_reopening() {
    // A tiny vocabulary makes two-word phrases of the most frequent words match nearly everywhere.
    let corpus = Corpus::new(40, 3, 15..=40);
    let docs = documents(&corpus);
    let dir = tempfile::tempdir().unwrap();
    let index = HistoryIndex::open(dir.path()).unwrap();
    for start in (0..SESSIONS).step_by(500) {
        let mut batch = index.batch().unwrap();
        for n in start..start + 500 {
            let generated = corpus.session(n);
            batch.put_session(&generated.entry, &generated.transcript).unwrap();
        }
        batch.commit().unwrap();
    }

    let mut rng = Rng::new(7);
    let mut phrases: Vec<Vec<String>> = Vec::new();
    // Phrases cut out of real documents (they match at least once), and phrases of the most frequent words.
    for length in 2..=5 {
        for _ in 0..12 {
            let (_, doc) = &docs[rng.below(docs.len() as u64) as usize];
            if doc.len() >= length {
                let at = rng.below((doc.len() - length + 1) as u64) as usize;
                phrases.push(doc[at..at + length].to_vec());
            }
        }
        let top: Vec<String> = (0..length).map(|k| corpus.vocabulary.word(k % 2).to_owned()).collect();
        phrases.push(top);
    }
    // Words in the wrong order and a phrase that cannot occur.
    phrases.push(vec![corpus.vocabulary.word(1).into(), corpus.vocabulary.word(0).into()]);
    phrases.push(vec!["nosuchword".into(), corpus.vocabulary.word(0).into()]);

    let (exact, capped) = check(&index, &docs, &phrases);
    assert!(exact >= 20 && capped >= 3, "the mix covers rare and frequent phrases: {exact} / {capped}");

    drop(index);
    let reopened = HistoryIndex::open(dir.path()).unwrap();
    check(&reopened, &docs, &phrases);
}

#[test]
fn h20b_phrases_still_highlight_and_respect_title_and_slop() {
    let index = HistoryIndex::in_memory().unwrap();
    let entry = h20_common::titled("a1", "s1", "Alpha beta notes", 1_000);
    h20_common::put(&index, &entry, &h20_common::chat(&[("gamma delta epsilon", "zeta eta")]));
    let hit = |text: &str| h20_common::search(&index, text);
    assert_eq!(h20_common::natives(&hit("\"alpha beta\"")), ["s1"], "title phrase");
    assert_eq!(h20_common::natives(&hit("\"delta epsilon\"")), ["s1"]);
    assert!(hit("\"delta gamma\"").is_empty(), "order matters");
    assert!(hit("\"gamma epsilon\"").is_empty(), "adjacent words only");
    assert_eq!(h20_common::natives(&hit("\"gamma epsilon\"~1")), ["s1"], "slop still works");
    assert!(hit("\"beta gamma\"").is_empty(), "no phrase across title and text");
    let found = hit("\"gamma delta epsilon\"");
    let snippet = found[0].snippet.as_ref().unwrap();
    let marked: Vec<&str> = snippet.highlights.iter().map(|r| &snippet.text[r.clone()]).collect();
    assert_eq!(marked, ["gamma", "delta", "epsilon"]);
}
