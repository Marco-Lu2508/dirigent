//! Acceptance tests of searching and editing the full-text index (docs/plans/P1-history-tasks.md, task H20,
//! tests 7 to 13).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod h20_common;
mod support;

use dirigent_history::{HistoryIndex, SearchQuery};
use h20_common::{assert_none, chat, natives, put, search, search_with, setup, titled};
use support::BASIC;

#[test]
fn h20_7_putting_a_session_again_removes_its_old_documents() {
    let index = HistoryIndex::in_memory().unwrap();
    put(&index, &titled("a1", "s1", "Zebra planning", 1_000), &chat(&[("alpha beta", "gamma answer")]));
    put(&index, &titled("a1", "s2", "Other", 900), &chat(&[("alpha unrelated", "kept")]));
    assert_eq!(natives(&search(&index, "alpha")).len(), 2);
    assert_eq!(natives(&search(&index, "zebra")), ["s1"]);
    assert_eq!(natives(&search(&index, "gamma")), ["s1"]);

    // The same key with another title and another conversation.
    put(&index, &titled("a1", "s1", "Giraffe notes", 2_000), &chat(&[("delta epsilon", "zeta answer")]));
    assert_eq!(natives(&search(&index, "alpha")), ["s2"], "the old words no longer match the session");
    assert_none(&search(&index, "gamma"));
    assert!(search(&index, "zebra").is_empty(), "the old title is gone as well");
    assert_eq!(natives(&search(&index, "delta")), ["s1"]);
    assert_eq!(natives(&search(&index, "giraffe")), ["s1"]);
    assert_eq!(
        natives(&search(&index, "answer")).len(),
        1,
        "s1 has exactly its new documents: 'kept' is s2's"
    );
}

#[test]
fn h20_8_remove_session_removes_every_document_of_the_session() {
    let index = HistoryIndex::in_memory().unwrap();
    for (native, own) in [("s1", "uniqueone"), ("s2", "uniquetwo"), ("s3", "uniquethree")] {
        let first = format!("common {own}");
        put(
            &index,
            &titled("a1", native, &format!("Title {own}"), 1_000),
            &chat(&[(first.as_str(), "first"), ("common again", "second")]),
        );
    }
    assert_eq!(natives(&search(&index, "common")).len(), 3);

    // A batch that is dropped changes nothing; a committed removal takes both turns and the title.
    let mut batch = index.batch().unwrap();
    batch.remove_session(&"a1:s1".parse().unwrap()).unwrap();
    assert_eq!(natives(&search(&index, "common")).len(), 3, "not visible before the commit");
    drop(batch);
    assert_eq!(natives(&search(&index, "uniqueone")), ["s1"]);

    let mut batch = index.batch().unwrap();
    batch.remove_session(&"a1:s2".parse().unwrap()).unwrap();
    batch.commit().unwrap();
    let mut left = natives(&search(&index, "common")).into_iter().map(str::to_owned).collect::<Vec<_>>();
    left.sort();
    assert_eq!(left, ["s1", "s3"]);
    assert!(search(&index, "uniquetwo").is_empty(), "the title document is gone too");
    assert!(search(&index, "second").iter().all(|hit| hit.key.native_id != "s2"));
    assert_eq!(natives(&search(&index, "uniquethree")), ["s3"]);
}

#[test]
fn h20_9_a_session_with_five_matching_turns_appears_once_with_its_best_turn() {
    let index = HistoryIndex::in_memory().unwrap();
    let filler = |n: usize| (0..n).map(|i| format!("filler{i}")).collect::<Vec<_>>().join(" ");
    let long_one = format!("needle {}", filler(30));
    let long_two = format!("needle {}", filler(25));
    let best = chat(&[
        (long_one.as_str(), "plain"),
        (long_two.as_str(), "plain"),
        ("needle needle", "needle"), // item 6: the shortest text with the most matches
        (long_one.as_str(), "plain"),
        (long_two.as_str(), "plain"),
    ]);
    put(&index, &titled("a1", "five", "needle in a title", 5_000), &best);
    let weak = format!("needle {}", filler(60));
    put(&index, &titled("a1", "weak", "Other", 4_000), &chat(&[(weak.as_str(), "x")]));

    let hits = search(&index, "needle");
    assert_eq!(natives(&hits), ["five", "weak"], "each session once, the stronger one first");
    assert_eq!(hits[0].item_index, Some(6), "the best turn, although the title matches as well");
    assert_eq!(hits[1].item_index, Some(0));
    assert!(hits[0].score >= hits[1].score);
    let snippet = hits[0].snippet.as_ref().unwrap();
    assert_eq!(snippet.highlights.len(), 3);

    // Limits: one session, and a limit of zero is one.
    let one = index.search(&SearchQuery { limit: 1, ..SearchQuery::new("needle") }).unwrap();
    assert_eq!(natives(&one), ["five"]);
    let zero = index.search(&SearchQuery { limit: 0, ..SearchQuery::new("needle") }).unwrap();
    assert_eq!(zero.len(), 1);
}

#[test]
fn h20_9_many_sessions_with_matches_in_every_turn_still_fill_the_page() {
    // 150 sessions with five matching turns each: 750 matching documents, more than the first collection takes.
    let index = HistoryIndex::in_memory().unwrap();
    let mut batch = index.batch().unwrap();
    for n in 0..150 {
        let turns: Vec<(String, String)> =
            (0..5).map(|t| (format!("needle turn{t} session{n}"), format!("reply {t}"))).collect();
        let turns: Vec<(&str, &str)> = turns.iter().map(|(u, a)| (u.as_str(), a.as_str())).collect();
        batch.put_session(&titled("a1", &format!("m{n:03}"), "Many", 1_000 + n), &chat(&turns)).unwrap();
    }
    batch.commit().unwrap();
    let hits = index.search(&SearchQuery { limit: 100, ..SearchQuery::new("needle") }).unwrap();
    assert_eq!(hits.len(), 100);
    let mut keys: Vec<_> = hits.iter().map(|hit| hit.key.clone()).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 100, "one hit per session");
}

#[test]
fn h20_10_odd_queries_return_without_error() {
    let setup = setup();
    setup.index_all();
    let index = &setup.index;
    let mut inputs: Vec<String> = [
        "\"unclosed",
        "AND",
        "***",
        "title:",
        "",
        "   ",
        "\"",
        "'",
        "(",
        ")",
        "((README)",
        "[1 TO",
        "{a TO b}",
        "README^",
        "README^x",
        "~",
        "\"README\"~",
        "-",
        "+",
        "OR OR",
        "NOT",
        "title:README OR",
        "key:claude-code:x",
        "session:abc",
        "updated_ms:[1 TO 2]",
        "agent:*",
        "*:*",
        "unknownfield:README",
        "/regex.*/",
        "\\",
        "\u{0}",
        "日本語",
        "🙂🙂🙂",
    ]
    .iter()
    .map(|text| (*text).to_owned())
    .collect();
    inputs.extend(["a".repeat(512), "README ".repeat(100), "é".repeat(2_000), "x".repeat(100_000)]);
    // Worst cases for a recursive parser: the longest query repeated punctuation can make.
    for unit in [
        "(",
        ")",
        "((",
        "[",
        "]",
        "{",
        "}",
        "\"",
        "'",
        "-",
        "+-",
        "^",
        "~",
        "*",
        "\\",
        ":",
        "AND ",
        "OR ",
        "NOT ",
        "title:",
        "README OR ",
    ] {
        inputs.push(unit.repeat(1_024));
    }
    inputs.push(format!("{}README{}", "(".repeat(15), ")".repeat(15)));
    inputs.push(format!("{}README{}", "(".repeat(40), ")".repeat(40)));
    for text in &inputs {
        let hits =
            index.search(&SearchQuery::new(text.as_str())).unwrap_or_else(|err| panic!("{text:?}: {err}"));
        assert!(hits.len() <= 3, "{text:?}");
    }
    assert_none(&search(index, ""));
    assert_none(&search(index, "   \n\t"));
    // Operators that work are still operators, also after being cut off.
    assert_eq!(natives(&search(index, "README OR zzzzzz")), [BASIC]);
    assert_eq!(natives(&search(index, "title:Demo")), [BASIC]);
    assert_eq!(natives(&search(index, &format!("{}README{}", "(".repeat(15), ")".repeat(15)))), [BASIC]);
    assert!(
        search(index, &format!("{}README{}", "(".repeat(40), ")".repeat(40))).is_empty(),
        "too deeply nested"
    );
    // No query matches everything, whatever it looks like.
    for all in ["*", "**", "*:*", "title:*", "(*)", "[* TO *]"] {
        assert!(search(index, all).is_empty(), "{all:?} must not list the whole index");
    }
}

#[test]
fn h20_11_prefixes_need_three_characters_and_a_trailing_star() {
    let index = HistoryIndex::in_memory().unwrap();
    put(&index, &titled("a1", "s1", "Letters", 3_000), &chat(&[("the letter r alone", "ok")]));
    put(&index, &titled("a1", "s2", "Readers", 2_000), &chat(&[("README is ready", "reading")]));
    put(&index, &titled("a1", "s3", "Else", 1_000), &chat(&[("edit src/main.rs now", "done")]));

    assert_eq!(natives(&search(&index, "rea*")), ["s2"], "README, ready and reading begin with rea");
    assert_eq!(natives(&search(&index, "REA*")), ["s2"], "case does not matter");
    assert_eq!(natives(&search(&index, "rea**")), ["s2"]);
    assert_eq!(natives(&search(&index, "letter -rea*")), ["s1"], "an excluded prefix");
    assert_eq!(natives(&search(&index, "rea* ready")), ["s2"], "prefixes combine with words");
    assert!(search(&index, "rea* alone").is_empty(), "all words must match");
    assert_eq!(
        natives(&search(&index, "src/mai*")),
        ["s3"],
        "a prefix after another word of the same token run"
    );

    // `r*` is too short for a prefix: the star is dropped and `r` is searched as a word.
    assert_eq!(natives(&search(&index, "r*")), ["s1"]);
    assert_eq!(natives(&search(&index, "r*")), natives(&search(&index, "r")));
    assert!(search(&index, "re*").is_empty(), "'re' is no word of any session");

    // Leading and inner wildcards are rejected: no hits, no error, and they do not widen other words.
    for rejected in ["*me", "*me*", "r*d", "*", "***", "*ready", "ready *me", "field:rea*", "title:rea*"] {
        let hits = index.search(&SearchQuery::new(rejected)).unwrap();
        assert!(hits.is_empty(), "{rejected:?} found {:?}", natives(&hits));
    }
    // A prefix is highlighted in the snippet like a word.
    let hit = &search(&index, "rea*")[0];
    let snippet = hit.snippet.as_ref().unwrap();
    let marked: Vec<&str> = snippet.highlights.iter().map(|range| &snippet.text[range.clone()]).collect();
    assert_eq!(marked, ["README", "ready", "reading"]);
}

#[test]
fn h20_12_highlights_lie_on_character_boundaries() {
    let index = HistoryIndex::in_memory().unwrap();
    let text = "Ünïcödé naïve Café ✓ 日本語 README tëst CAFÉ 🙂 café";
    put(&index, &titled("a1", "u1", "Ünïcödé", 1_000), &chat(&[(text, "Ça va très bien, merci beaucoup")]));
    let hits = search(&index, "café");
    assert_eq!(natives(&hits), ["u1"]);
    let snippet = hits[0].snippet.as_ref().unwrap();
    assert_eq!(snippet.highlights.len(), 3);
    for range in &snippet.highlights {
        assert!(
            snippet.text.is_char_boundary(range.start) && snippet.text.is_char_boundary(range.end),
            "{range:?}"
        );
        assert_eq!(snippet.text[range.clone()].to_lowercase(), "café");
    }
    assert!(
        snippet.highlights.windows(2).all(|pair| pair[0].end <= pair[1].start),
        "ordered, without overlap"
    );

    // A long text with multi-byte words: the snippet is a window around the match, cut between words.
    let words: Vec<String> = (0..400).map(|n| format!("wörd{n}ü")).collect();
    let long = format!("{} Ångström {}", words[..200].join(" "), words[200..].join(" "));
    put(&index, &titled("a1", "u2", "Long", 900), &chat(&[(&long, "x")]));
    let hits = search(&index, "ångström");
    assert_eq!(natives(&hits), ["u2"]);
    let snippet = hits[0].snippet.as_ref().unwrap();
    assert!(snippet.text.len() < 400, "{}", snippet.text.len());
    assert!(snippet.text.contains("Ångström"));
    assert_eq!(snippet.highlights.len(), 1);
    let range = snippet.highlights[0].clone();
    assert_eq!(&snippet.text[range], "Ångström");
    assert!(!snippet.text.contains('\n'));
    // The window starts and ends at word boundaries, never inside a multi-byte word.
    assert!(snippet.text.starts_with("wörd") && snippet.text.ends_with('ü'), "{:?}", snippet.text);
}

#[test]
fn h20_13_a_schema_version_mismatch_recreates_the_index_and_marks_sessions_pending() {
    let setup = setup();
    assert_eq!(setup.index_all(), 3);
    let (dir, old_id) = (setup.index_dir(), setup.index.id().to_owned());
    assert_eq!(natives(&search(&setup.index, "README")), [BASIC]);
    drop(setup.index);

    // Reopened with the same layout: same index, same documents, nothing pending.
    let same = HistoryIndex::open(&dir).unwrap();
    assert_eq!(same.id(), old_id);
    assert_eq!(natives(&search(&same, "README")), [BASIC]);
    assert!(!setup.catalog.bind_index(same.id()).unwrap());
    assert_none(&setup.catalog.pending_index(10).unwrap());
    drop(same);

    // A directory written with another layout version is recreated: empty, with a new identity.
    let other = HistoryIndex::open_with_schema_version(&dir, 0).unwrap();
    assert_ne!(other.id(), old_id);
    assert_none(&search(&other, "README"));
    drop(other);
    let current = HistoryIndex::open(&dir).unwrap();
    assert!(search(&current, "README").is_empty(), "and again when this build opens it");
    assert!(setup.catalog.bind_index(current.id()).unwrap(), "the catalog notices the other index");
    assert_eq!(setup.catalog.pending_index(10).unwrap().len(), 3, "every session is pending again");
    assert_eq!(h20_common::index_pending(&setup.catalog, &current, &setup.registry), 3);
    assert_eq!(natives(&search(&current, "README")), [BASIC]);
    let hits = search_with(&current, "README", dirigent_history::SearchFilter::default());
    assert_eq!(hits.len(), 1);
}
