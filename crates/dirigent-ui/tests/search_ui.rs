//! Native tests of the pure search state (ED25 tests 1 to 6, the state half). The DOM half of tests 1, 2 and 6 (row node
//! identity, the rendered rows, the arrow keys in the input) needs a browser and is not run on this host.

#![allow(dead_code)]
// Test-only file: assertions use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/windowing.rs"]
mod windowing;

#[path = "../src/search/content.rs"]
mod content;

#[path = "../src/search/finder.rs"]
mod finder;

use content::{ContentSearch, NOTICE, PanelOptions, ROW_PX, split_globs, visible_rows};
use dirigent_types::{ContentMatch, FileMatch, SearchEvent, WorkspacePath};
use finder::{DEBOUNCE_MS, Finder, FinderKey, key_of};

fn file(path: &str) -> FileMatch {
    FileMatch { path: WorkspacePath(path.to_owned()), score: 1, match_ranges: vec![] }
}

fn hit(i: u32) -> ContentMatch {
    ContentMatch {
        path: WorkspacePath(format!("src/f{i}.rs")),
        line: i,
        col: 0,
        preview: format!("line {i}"),
        ranges: vec![(0, 4)],
    }
}

fn batch(from: u32, count: u32) -> SearchEvent {
    SearchEvent::Batch { matches: (from..from + count).map(hit).collect() }
}

// Test 1: query "a" gives the SEARCH_FILES results; ArrowDown moves the highlight; Enter records the highlighted path.
#[test]
fn finder_query_results_arrow_down_and_enter_choose_the_highlighted_path() {
    let mut f = Finder::default();
    f.open();
    f.set_query("a", 0);
    assert_eq!(f.take_due(DEBOUNCE_MS), Some("a".to_owned()));
    f.set_results("a", vec![file("alpha.md"), file("beta.md"), file("gamma.md")]);
    assert_eq!(f.selected, 0);
    f.move_by(1);
    assert_eq!(f.highlighted().map(|m| m.path.0.clone()), Some("beta.md".to_owned()));
    assert_eq!(f.choose(), Some(WorkspacePath("beta.md".to_owned())));
    assert_eq!(f.opened, Some(WorkspacePath("beta.md".to_owned())));
    assert!(!f.open);
}

#[test]
fn arrow_moves_stop_at_both_ends() {
    let mut f = Finder::default();
    f.set_results("a", vec![file("a"), file("b")]);
    f.set_query("a", 0);
    f.set_results("a", vec![file("a"), file("b")]);
    f.move_by(-1);
    assert_eq!(f.selected, 0);
    f.move_by(5);
    assert_eq!(f.selected, 1);
}

#[test]
fn enter_with_no_results_chooses_nothing() {
    let mut f = Finder::default();
    f.open();
    assert_eq!(f.choose(), None);
    assert!(f.open);
}

#[test]
fn debounce_sends_only_after_80ms_of_quiet_and_only_the_last_query() {
    let mut f = Finder::default();
    f.set_query("a", 0);
    f.set_query("ab", 50);
    assert_eq!(f.take_due(50 + DEBOUNCE_MS - 1), None);
    assert_eq!(f.take_due(50 + DEBOUNCE_MS), Some("ab".to_owned()));
    assert_eq!(f.take_due(1_000), None);
}

#[test]
fn an_answer_to_a_query_no_longer_typed_is_dropped() {
    let mut f = Finder::default();
    f.set_query("ab", 0);
    f.set_results("a", vec![file("stale")]);
    assert_eq!(f.results.len(), 0);
}

#[test]
fn close_drops_the_pending_request() {
    let mut f = Finder::default();
    f.set_query("a", 0);
    f.close();
    assert_eq!(f.take_due(1_000), None);
}

#[test]
fn keys_map_only_the_four_finder_keys() {
    assert_eq!(key_of("ArrowUp"), Some(FinderKey::Up));
    assert_eq!(key_of("ArrowDown"), Some(FinderKey::Down));
    assert_eq!(key_of("Enter"), Some(FinderKey::Enter));
    assert_eq!(key_of("Escape"), Some(FinderKey::Escape));
    assert_eq!(key_of("a"), None);
}

// Test 2: starting a search and three batches of 250 matches in total give 250 rows, in order.
#[test]
fn three_batches_append_250_rows_in_order() {
    let mut s = ContentSearch::default();
    s.start("s1".to_owned());
    assert!(s.apply("s1", batch(0, 100)));
    assert!(s.apply("s1", batch(100, 100)));
    assert!(s.apply("s1", batch(200, 50)));
    assert_eq!(s.rows.len(), 250);
    assert_eq!(s.rows[0].line, 0);
    assert_eq!(s.rows[249].line, 249);
}

// Test 3: Stop returns the current id; after Done no row is added.
#[test]
fn stop_returns_the_current_id_and_later_batches_are_ignored() {
    let mut s = ContentSearch::default();
    s.start("s1".to_owned());
    assert!(s.apply("s1", batch(0, 10)));
    assert_eq!(s.stop(), Some("s1".to_owned()));
    assert!(!s.apply("s1", batch(10, 10)));
    assert_eq!(s.rows.len(), 10);
    assert_eq!(s.stop(), None);
}

#[test]
fn done_finishes_the_stream_and_records_truncation() {
    let mut s = ContentSearch::default();
    s.start("s1".to_owned());
    assert!(s.apply("s1", SearchEvent::Done { truncated: true, elapsed_ms: 12 }));
    assert!(s.finished);
    assert!(s.truncated);
    assert_eq!(s.elapsed_ms, 12);
    assert!(!s.apply("s1", batch(0, 5)));
    assert_eq!(s.rows.len(), 0);
}

#[test]
fn progress_and_failed_are_recorded() {
    let mut s = ContentSearch::default();
    s.start("s1".to_owned());
    assert!(s.apply("s1", SearchEvent::Progress { scanned: 25, total: 100 }));
    assert!((s.fraction() - 0.25).abs() < f64::EPSILON);
    assert!(s.apply("s1", SearchEvent::Failed { message: "boom".to_owned() }));
    assert_eq!(s.failed.as_deref(), Some("boom"));
    assert!(s.finished);
}

// Test 4: an event with another search id adds no row.
#[test]
fn event_of_another_search_id_is_ignored() {
    let mut s = ContentSearch::default();
    s.start("s1".to_owned());
    assert!(!s.apply("other", batch(0, 3)));
    assert_eq!(s.rows.len(), 0);
}

#[test]
fn events_before_any_search_are_ignored() {
    let mut s = ContentSearch::default();
    assert!(!s.apply("s1", batch(0, 3)));
    assert_eq!(s.rows.len(), 0);
}

// Test 5: the notice text is present in the panel's constant.
#[test]
fn notice_text_is_the_security_notice() {
    assert_eq!(NOTICE, "Results include any text file in the project");
}

// Test 6: 5,000 results mount at most 80 rows, at any scroll position.
#[test]
fn five_thousand_results_mount_at_most_80_rows() {
    let total = 5_000;
    for top in [0.0, 1_200.0, 60_000.0, 119_520.0] {
        let range = visible_rows(total, top, 480.0);
        assert!(range.len() <= 80, "scroll {top}: {} rows", range.len());
        assert!(!range.is_empty());
    }
    assert_eq!(visible_rows(total, 0.0, 480.0).start, 0);
    assert_eq!(visible_rows(total, 119_520.0, 480.0).end, total);
    assert_eq!(ROW_PX, 24.0);
}

#[test]
fn globs_split_trim_and_drop_blanks() {
    assert_eq!(split_globs(" *.rs , ,src/**,"), vec!["*.rs".to_owned(), "src/**".to_owned()]);
    assert_eq!(split_globs("  ").len(), 0);
}

#[test]
fn panel_options_build_the_wire_options() {
    let o = PanelOptions {
        regex: true,
        case_sensitive: true,
        whole_word: false,
        include: "*.rs".to_owned(),
        exclude: "target/**, *.lock".to_owned(),
    };
    let w = o.to_search_options();
    assert!(w.regex && w.case_sensitive && !w.whole_word);
    assert_eq!(w.include, vec!["*.rs".to_owned()]);
    assert_eq!(w.exclude, vec!["target/**".to_owned(), "*.lock".to_owned()]);
    assert_eq!(w.max_results, 10_000);
}
